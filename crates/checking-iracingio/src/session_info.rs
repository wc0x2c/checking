//! Reads the values that the sender needs from the session info of iRacing.

use anyhow::{Context, Result};
use serde::Deserialize;
use serde::de::DeserializeOwned;

const DRIVER_SECTION: &str = "DriverInfo";

/// Fields whose text comes from the user.
const NAME_FIELDS: [&str; 5] = [
    "AbbrevName",
    "DriverSetupName",
    "Initials",
    "TeamName",
    "UserName",
];

#[derive(Debug, Deserialize)]
struct DriverList {
    #[serde(rename = "DriverInfo")]
    driver_info: DriverInfoSection,
}

#[derive(Debug, Deserialize)]
struct DriverInfoSection {
    #[serde(rename = "Drivers", default)]
    drivers: Vec<SessionDriver>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct SessionDriver {
    #[serde(rename = "CarIdx")]
    pub car_idx: i32,
    #[serde(rename = "UserName", default)]
    pub user_name: String,
    #[serde(rename = "CarNumber", default)]
    pub car_number: String,
    #[serde(rename = "CarClassID", default)]
    pub car_class_id: i32,
    #[serde(rename = "CarIsPaceCar", default)]
    pub is_pace_car: i32,
    #[serde(rename = "IRating", default)]
    pub irating: i32,
    #[serde(rename = "LicString", default)]
    pub lic_string: String,
    #[serde(rename = "CarClassEstLapTime", default)]
    pub car_class_est_lap_time: f32,
}

impl SessionDriver {
    /// Reads the drivers from the session info.
    pub fn list(session_info: &str) -> Result<Vec<Self>> {
        let list: DriverList = parse_driver_info(session_info)
            .context("Cannot read the drivers from the iRacing session info")?;
        Ok(list.driver_info.drivers)
    }
}

/// Parses only the `DriverInfo` section, so that a bad value in a different section does no harm.
///
/// iRacing does not always quote the names correctly. If the section is not valid YAML, this
/// function quotes the names and parses it again.
pub fn parse_driver_info<T: DeserializeOwned>(session_info: &str) -> Result<T> {
    let header = format!("{DRIVER_SECTION}:");
    let section = session_info
        .lines()
        .skip_while(|line| line.trim_end() != header)
        .enumerate()
        .take_while(|(index, line)| *index == 0 || line.is_empty() || line.starts_with(' '))
        .map(|(_, line)| line)
        .collect::<Vec<_>>();
    serde_yaml::from_str(&section.join("\n")).or_else(|_| {
        let quoted = section
            .iter()
            .map(|line| quote_name(line))
            .collect::<Vec<_>>();
        Ok(serde_yaml::from_str(&quoted.join("\n"))?)
    })
}

/// Puts the text of a name field in quotes. Returns the other lines with no change.
fn quote_name(line: &str) -> String {
    let Some((key, value)) = line.split_once(':') else {
        return line.to_owned();
    };
    if !NAME_FIELDS.contains(&key.trim_start_matches([' ', '-'])) {
        return line.to_owned();
    }
    let value = value.trim();
    let name = value
        .strip_prefix('"')
        .and_then(|name| name.strip_suffix('"'))
        .unwrap_or(value);
    let escaped = name.replace('\\', "\\\\").replace('"', "\\\"");
    format!("{key}: \"{escaped}\"")
}

/// Returns the track length in meters. The value can be in km or miles, as in iFL03.
pub fn track_length_m(session_info: &str) -> Option<f32> {
    // The line is, for example, `TrackLength: 3.50 km` under `WeekendInfo:`.
    let value = first_value(session_info, "TrackLength:")?;
    let mut parts = value.trim().trim_matches(['\'', '"']).split_whitespace();
    let number: f32 = parts.next()?.parse().ok()?;
    let unit = parts.next().unwrap_or_default().to_lowercase();
    let meters = if unit.contains("km") {
        number * 1000.0
    } else if unit.contains("mi") {
        number * 1609.344
    } else {
        number
    };
    (meters.is_finite() && meters > 0.0).then_some(meters)
}

/// Returns the ID of the race server. It is 0 in a session that is not on a server.
pub fn sub_session_id(session_info: &str) -> Option<i32> {
    first_value(session_info, "SubSessionID:")?
        .trim()
        .parse()
        .ok()
}

/// Returns the text after the first `key`. The key includes the colon.
fn first_value<'a>(session_info: &'a str, key: &str) -> Option<&'a str> {
    session_info
        .lines()
        .find_map(|line| line.trim().strip_prefix(key))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session_info(user_name: &str) -> String {
        format!(
            "---\nWeekendInfo:\n TrackLength: 2.4609 km\n Bad: \"\n\nDriverInfo:\n DriverCarIdx: 1\n \
             Drivers:\n - CarIdx: 1\n   UserName: {user_name}\n   CarNumber: \"07\"\n   \
             CarClassID: 117\n   CarIsPaceCar: 0\n   IRating: 5970\n   LicString: A 4.47\n   \
             CarClassEstLapTime: 25.0535\n\nSplitTimeInfo:\n Bad: \"\n...\n"
        )
    }

    #[test]
    fn drivers_have_all_values() {
        assert_eq!(
            SessionDriver::list(&session_info("\"Ann Lee\"")).unwrap(),
            [SessionDriver {
                car_idx: 1,
                user_name: "Ann Lee".to_owned(),
                car_number: "07".to_owned(),
                car_class_id: 117,
                is_pace_car: 0,
                irating: 5970,
                lic_string: "A 4.47".to_owned(),
                car_class_est_lap_time: 25.0535,
            }]
        );
    }

    #[test]
    fn names_that_are_not_valid_yaml_are_read() {
        for (yaml, expected) in [
            ("[TAG] Ann: Lee", "[TAG] Ann: Lee"),
            ("\"Ann \"Ace\" Lee\"", "Ann \"Ace\" Lee"),
            ("@ann", "@ann"),
            ("\"Ann\\q\"", "Ann\\q"),
            ("Ann O'Lee", "Ann O'Lee"),
        ] {
            let drivers = SessionDriver::list(&session_info(yaml)).unwrap();
            assert_eq!(drivers[0].user_name, expected);
        }
    }

    #[test]
    fn session_info_with_no_drivers_gives_an_error() {
        assert!(SessionDriver::list("WeekendInfo:\n TrackLength: 1 km\n").is_err());
    }

    #[test]
    fn sub_session_id_is_not_the_session_id() {
        let yaml = "WeekendInfo:\n SessionID: 87654321\n SubSessionID: 12345678\n";
        assert_eq!(sub_session_id(yaml), Some(12_345_678));
        assert_eq!(sub_session_id("WeekendInfo:\n SessionID: 1\n"), None);
    }

    #[test]
    fn track_length_has_a_unit() {
        for (value, expected) in [
            ("3.50 km", Some(3500.0)),
            ("2.0 mi", Some(3218.688)),
            ("'4000'", Some(4000.0)),
            ("0.0 km", None),
            ("unknown", None),
        ] {
            let yaml = format!("WeekendInfo:\n TrackLengthOfficial: 9 km\n TrackLength: {value}\n");
            assert_eq!(track_length_m(&yaml), expected, "{value}");
        }
    }
}
