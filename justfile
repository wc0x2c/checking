# Run `just cross-image` one time before the first build.
windows profile="release": gpui-shaders
    # cargo clean
    # This recipe uses the custom image and not the stock image that Cross.toml
    # names. Cargo caches host build scripts in ./target. A build script that
    # the Arch image compiles links against a newer glibc, so it cannot run in
    # the stock image. With the stock image and these cached build scripts,
    # `ring` fails with "GLIBC_2.28 not found".
    GPUI_SHADERS_DIR={{shaders_dir}} \
    CROSS_TARGET_X86_64_PC_WINDOWS_GNU_IMAGE=checking-cross-win-ai:latest \
        cross build --profile {{profile}} --target x86_64-pc-windows-gnu --bins

# Copy a test build to the share. `name` is the file name there, because Windows locks a program that
# runs.
deploy name="checking.exe": (windows "deploy")
    cp target/x86_64-pc-windows-gnu/deploy/checking.exe "/mnt/spacefolder_void/{{name}}"

# Build the custom cross image (Arch mingw with Windows 10 headers) one time.
cross-image:
    docker build -f docker/cross-windows-ai.Dockerfile -t checking-cross-win-ai:latest docker/

shaders_dir := justfile_directory() / "target/gpui-shaders"

# gpui draws with Direct3D 11. On Windows, its build script compiles the HLSL
# shaders with fxc.exe, which runs only on Windows. A cross build reads them from
# GPUI_SHADERS_DIR. This recipe runs Microsoft fxc.exe under Wine in the
# gwihlidal/fxc image. The modules and the flags are the same as in the release
# build of gpui_renderer_d3d11/build.rs. If a gpui update adds a module, the
# cross build stops with "Failed to copy ... from GPUI_SHADERS_DIR".
# Compile the gpui shaders for a Windows cross build, in target/gpui-shaders/.
gpui-shaders:
    #!/usr/bin/env bash
    set -euo pipefail
    renderer=$(cargo metadata --format-version 1 --filter-platform {{windows_target}} \
        | jq -r '.packages[] | select(.name == "gpui_renderer_d3d11") | .manifest_path')
    hlsl="$(dirname "$renderer")/src/shaders.hlsl"
    out={{shaders_dir}}
    mkdir -p "$out"
    if [ "$out/quad_vs.cso" -nt "$hlsl" ]; then
        exit 0
    fi
    rm -f "$out"/*.cso
    cp "$hlsl" "$out/shaders.hlsl"
    for module in quad opaque_quad shadow path_tile underline monochrome_sprite \
        subpixel_sprite polychrome_sprite; do
        for stage in "vertex vs" "fragment ps"; do
            set -- $stage
            docker run --rm -e WINEDLLOVERRIDES=d3dcompiler_47=n \
                -v "$out":/work -w /work --entrypoint wine gwihlidal/fxc \
                /fxc/fxc.exe /nologo /T "${2}_4_1" /E "${module}_$1" \
                /Fo "${module}_$2.cso" /O3 shaders.hlsl > /dev/null
            [ -s "$out/${module}_$2.cso" ] || { echo "fxc failed: ${module}_$2"; exit 1; }
        done
    done

build:
    cargo build --release

test *args: build
    cargo nextest run --release {{args}}

# The same as `test`. The workspace has no slow tests yet.
quick-test *args: build
    cargo nextest run --release {{args}}

# The iRacing sender compiles only for Windows, so lint that target too.
lint:
    cargo fmt
    cargo clippy --all-targets -- -D warnings
    cargo clippy --target {{windows_target}} --all-targets -- -D warnings

# Cargo publishes each crate after the crates it needs. Give `--dry-run` to
# check without upload.
# Publish every crate of the workspace to crates.io.
publish *args:
    cargo publish --workspace {{args}}

windows_target := "x86_64-pc-windows-gnu"

# This recipe uses the image that Cross.toml names. If the stock image fails
# with "GLIBC_2.28 not found", set CROSS_TARGET_X86_64_PC_WINDOWS_GNU_IMAGE as
# the `windows` recipe does.
# Build the Windows binary that a release attaches, in target/x86_64-pc-windows-gnu/dist/.
dist: gpui-shaders
    GPUI_SHADERS_DIR={{shaders_dir}} cross build --locked --profile dist --target {{windows_target}} --bin checking

# The zip holds the Windows binary, the README and the licenses.
# Put the assets of a release in target/release-assets/. Give the tag, as `v0.1.0`.
release-assets tag: dist
    #!/usr/bin/env bash
    set -euo pipefail
    out=target/release-assets
    rm -rf "$out"
    mkdir -p "$out"
    zip --junk-paths "$out/checking-{{tag}}-{{windows_target}}.zip" \
        "target/{{windows_target}}/dist/checking.exe" \
        README.md LICENSE-APACHE LICENSE-MIT
    ls "$out"
