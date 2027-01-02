# The About page shows this commit. `-dirty` means that the build has changes without a commit.
export CHECKING_COMMIT := `git describe --always --dirty --exclude '*' 2>/dev/null || true`

# Run `just cross-image` one time before the first build.
windows profile="release": gpui-shaders
    GPUI_SHADERS_DIR={{shaders_dir}} \
        cross build --profile {{profile}} --target x86_64-pc-windows-gnu --bins

# Copy a test build to the share. `name` is the file name there, because Windows locks a program that
# runs.
deploy name="checking.exe": (windows "deploy")
    cp target/x86_64-pc-windows-gnu/deploy/checking.exe "/mnt/spacefolder_void/{{name}}"

# Build the custom cross image (Arch mingw with Windows 10 headers) one time.
cross-image:
    docker build -f docker/cross-windows-ai.Dockerfile -t checking-cross-win-ai:latest docker/

shaders_dir := justfile_directory() / "target/gpui-shaders"

# The digest pins the image, because its output goes into the released binary.
fxc_image := "gwihlidal/fxc@sha256:6f566808fa3f51993f1d839931a7560907edd90f84133edaa40fc0af0c57dbda"

# gpui draws with Direct3D 11. On Windows, its build script compiles the HLSL
# shaders with fxc.exe, which runs only on Windows. A cross build reads them from
# GPUI_SHADERS_DIR. This recipe runs Microsoft fxc.exe under Wine in the
# gwihlidal/fxc image. The modules and the flags are the same as in the release
# build of gpui_renderer_d3d11/build.rs. If a gpui update adds a module, the
# cross build stops with "Failed to copy ... from GPUI_SHADERS_DIR".
# The seccomp profile of Docker 29 on GitHub stops the sockets of the 32-bit Wine.
# Compile the gpui shaders for a Windows cross build, in target/gpui-shaders/.
gpui-shaders:
    #!/usr/bin/env bash
    set -euo pipefail
    renderer=$(cargo metadata --format-version 1 --filter-platform {{windows_target}} \
        | jq -r '.packages[] | select(.name == "gpui_renderer_d3d11") | .manifest_path')
    hlsl="$(dirname "$renderer")/src/shaders.hlsl"
    out={{shaders_dir}}
    mkdir -p "$out"
    # Cargo gives the source an old date, so compare the content. The loop below
    # makes `polychrome_sprite_ps.cso` last.
    if [ -s "$out/polychrome_sprite_ps.cso" ] && cmp -s "$hlsl" "$out/shaders.hlsl"; then
        exit 0
    fi
    rm -f "$out"/*.cso
    cp "$hlsl" "$out/shaders.hlsl"
    for module in quad opaque_quad shadow path_tile underline monochrome_sprite \
        subpixel_sprite polychrome_sprite; do
        for stage in "vertex vs" "fragment ps"; do
            set -- $stage
            docker run --rm --network none --security-opt seccomp=unconfined \
                -e WINEDLLOVERRIDES=d3dcompiler_47=n \
                -v "$out":/work -w /work --entrypoint wine {{fxc_image}} \
                /fxc/fxc.exe /nologo /T "${2}_4_1" /E "${module}_$1" \
                /Fo "${module}_$2.cso" /O3 shaders.hlsl > /dev/null
            [ -s "$out/${module}_$2.cso" ] || { echo "fxc failed: ${module}_$2"; exit 1; }
        done
    done

build:
    cargo build --release

# Make the Windows icon again after a change of the SVG. This needs rsvg-convert and ImageMagick.
icon:
    #!/usr/bin/env bash
    set -euo pipefail
    out=target/icon
    mkdir -p "$out"
    pngs=()
    for size in 16 20 24 32 40 48 64 256; do
        rsvg-convert -w $size -h $size checking-cli/icon/checking.svg -o "$out/$size.png"
        pngs+=("$out/$size.png")
    done
    magick "${pngs[@]}" checking-cli/icon/checking.ico

test *args: build
    cargo nextest run --release {{args}}

# The same as `test`. The workspace has no slow tests yet.
quick-test *args: build
    cargo nextest run --release {{args}}

# The iRacing sender compiles only for Windows, so lint that target too.
lint:
    cargo fmt
    cargo clippy --all-targets -- -D warnings
    cargo clippy -p checking-cli --all-targets --features screenshots -- -D warnings
    cargo clippy --target {{windows_target}} --all-targets -- -D warnings

# Make the images of the README again, in docs/. Look at the changed images before you commit them.
screenshots: draw-screenshots
    cp -r {{screenshots_dir}}/. docs/

# Fail if the images in docs/ are not the same as the images that the source gives.
check-screenshots: draw-screenshots
    #!/usr/bin/env bash
    set -euo pipefail
    hashes() { (cd "$1" && sha256sum overlays/*.png pages/*.png); }
    if ! diff <(hashes docs) <(hashes {{screenshots_dir}}); then
        echo "These images in docs/ (<) are not the same as the new ones (>) in {{screenshots_dir}}."
        echo "Look at the new images. If they are correct, run \`just screenshots\` and commit them."
        exit 1
    fi
    echo "The images in docs/ are correct."

screenshots_dir := justfile_directory() / "target/screenshots"

# The test runs in a container, because the fonts and the renderer of each computer are different.
[private]
draw-screenshots:
    #!/usr/bin/env bash
    set -euo pipefail
    docker build --quiet -f docker/screenshots.Dockerfile -t checking-screenshots:latest docker/ > /dev/null
    test=$(cargo test -p checking-cli --features screenshots --no-run --message-format=json \
        | jq -r 'select(.reason == "compiler-artifact" and .profile.test and .target.name == "checking") | .executable')
    rm -rf {{screenshots_dir}}
    mkdir -p {{screenshots_dir}}
    docker run --rm --network none --user "$(id -u):$(id -g)" --env HOME=/tmp \
        --env SCREENSHOTS_DIR=/screenshots --volume {{screenshots_dir}}:/screenshots \
        --volume "$test":/checking-test:ro checking-screenshots:latest \
        /checking-test --ignored --exact screenshots::draw_readme_images

# Cargo publishes each crate after the crates it needs. Give `--dry-run` to
# check without upload.
# Publish every crate of the workspace to crates.io.
publish *args:
    cargo publish --workspace {{args}}

windows_target := "x86_64-pc-windows-gnu"

# Build the Windows binary that a release attaches, in target/x86_64-pc-windows-gnu/dist/.
dist: cross-image gpui-shaders
    GPUI_SHADERS_DIR={{shaders_dir}} cross build --locked --profile dist --target {{windows_target}} --bin checking

# The licenses of the crates, of the Rust standard library and of the MinGW
# runtime require these texts in a binary release.
# Write the licenses of all the code in the Windows binary to target/third-party-licenses/.
third-party-licenses: cross-image
    #!/usr/bin/env bash
    set -euo pipefail
    out=target/third-party-licenses
    rm -rf "$out"
    mkdir -p "$out/texts"
    cargo metadata --format-version 1 --locked --filter-platform {{windows_target}} \
        | jq -r '.packages[] | select(.source != null)
            | [.name, .version, .manifest_path, .license // "see the text",
               .repository // "https://crates.io/crates/" + .name, (.authors | join(", "))]
            | @tsv' | sort > "$out/packages.tsv"
    cargo tree --locked -p checking-cli --target {{windows_target}} -e normal --prefix none \
        | awk '{ print $1 "\t" substr($2, 2) }' | sort -u > "$out/linked.tsv"
    list="$out/THIRD-PARTY-LICENSES.txt"
    echo "checking contains these packages. The license texts come after the list." > "$list"
    # Many packages have the same text, so each text is in the file one time.
    while IFS=$'\t' read -r name version manifest license repository authors; do
        grep -qxF "$name"$'\t'"$version" "$out/linked.tsv" || continue
        printf '\n%s %s\n  License: %s\n  Source: %s\n' \
            "$name" "$version" "$license" "$repository" >> "$list"
        dir=$(dirname "$manifest")
        found=
        while IFS= read -r -d '' file; do
            found=1
            hash=$(sha256sum < "$file" | cut -c 1-12)
            cp "$file" "$out/texts/$hash"
            echo "  Text: $hash (${file#"$dir"/})" >> "$list"
        done < <(find "$dir" -maxdepth 2 -type f \( -ipath "$dir/licen[cs]e*" \
            -o -ipath "$dir/copy*" -o -ipath "$dir/notice*" -o -ipath "$dir/unlicense*" \) -print0 | sort -z)
        # LICENSE-MIT and LICENSE-APACHE of the zip have the text of these licenses.
        [ -n "$found" ] || echo "  Authors: ${authors:-see the source}. The package has no license file." >> "$list"
    done < "$out/packages.tsv"
    for text in "$out"/texts/*; do
        printf '\n\n===== Text: %s =====\n\n' "$(basename "$text")" >> "$list"
        cat "$text" >> "$list"
    done
    printf '\n\n===== MinGW-w64 runtime =====\n\n' >> "$list"
    docker run --rm checking-cross-win-ai:latest \
        cat /usr/share/licenses/mingw-w64-crt/COPYING.MinGW-w64-runtime.txt >> "$list"
    cp "$(rustc --print sysroot)/share/doc/rust/COPYRIGHT-library.html" "$out/RUST-LIBRARY-LICENSES.html"

# The zip holds the Windows binary, the README and the licenses, also those of the dependencies.
# Put the assets of a release in target/release-assets/. Give the tag, as `v0.1.0`.
release-assets tag: dist third-party-licenses
    #!/usr/bin/env bash
    set -euo pipefail
    out=target/release-assets
    rm -rf "$out"
    mkdir -p "$out"
    zip --junk-paths "$out/checking-{{tag}}-{{windows_target}}.zip" \
        "target/{{windows_target}}/dist/checking.exe" \
        README.md LICENSE-APACHE LICENSE-MIT \
        target/third-party-licenses/THIRD-PARTY-LICENSES.txt \
        target/third-party-licenses/RUST-LIBRARY-LICENSES.html
    ls "$out"
