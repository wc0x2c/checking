# The fonts and the software renderer for `just screenshots`.
#
# A different version of these packages can change some pixels, so the base
# image and the date of the package archive are fixed. After a change here, run
# `just screenshots` and look at the new images.
FROM archlinux:base-20260719.0.558177@sha256:592e11bd99ab579f933a0cb77a8f66e2f3ae57f5eafacf13aea44a6e98ef21ae

RUN echo 'Server = https://archive.archlinux.org/repos/2027/01/01/$repo/os/$arch' > /etc/pacman.d/mirrorlist \
    && pacman -Syyu --noconfirm \
        fontconfig \
        libxcb \
        libxkbcommon \
        libxkbcommon-x11 \
        noto-fonts \
        noto-fonts-emoji \
        openssl \
        vulkan-icd-loader \
        vulkan-swrast \
    && pacman -Scc --noconfirm

# The renderer uses more instructions on a newer CPU, and then it can round
# differently. These settings give each x86-64 CPU the same instructions.
ENV LP_NATIVE_VECTOR_WIDTH=128 \
    GALLIUM_OVERRIDE_CPU_CAPS=sse4.1
