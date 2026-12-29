NWB VIDEO 11.0.5 • Linux x86_64 beta

1. Check your system

Extract the archive in your home directory. Open a terminal there. This is a
native application. It needs glibc 2.39 or later, X11 or Wayland with XWayland,
OpenGL, ALSA and the Wayland client library. ARM and musl are unsupported.

    uname -m
    ldd --version
    ldd ./nwb-video

Install any missing libraries. For older glibc systems, build from source on
the target distribution and use a compatible local FFmpeg installation.

2. Install desktop dependencies for your distribution

Ubuntu 24.04 / Mint 22 / Debian 13
    sudo apt update
    sudo apt install libasound2t64 libwayland-client0 libgl1 libxkbcommon-x11-0 xwayland xdg-utils fontconfig

Fedora Workstation
    sudo dnf install alsa-lib libwayland-client libglvnd-glx libxkbcommon-x11 xorg-x11-server-Xwayland xdg-utils fontconfig

Arch / EndeavourOS / Manjaro
    sudo pacman -Syu --needed alsa-lib wayland libglvnd libxkbcommon-x11 xorg-xwayland xdg-utils fontconfig

Install xdg-desktop-portal and the backend for your desktop if file dialogs
do not appear. GNOME and KDE normally provide these. On other distributions,
install equivalent packages.

3. Test and run without installation

    chmod +x nwb-video ffmpeg ffprobe *.sh
    ./check-gpu.sh 2>&1 | tee gpu-report.txt
    ./nwb-video

The check encodes four synthetic frames per mode. It never reads your videos.
Expect errors for absent hardware. Check the codec menu after the first scan.
With zero working encoders you can still copy a video stream.

4. Optional installation

Close any running copy before updating. Run ./install.sh as your normal user.
Open NWB VIDEO from the applications menu. To uninstall, run

    bash ~/.local/opt/nwb-video/uninstall.sh

Settings and the queue remain in the VideoForge folder under XDG_CONFIG_HOME
or ~/.config. Automatic shutdown needs systemd and session permission.

5. Hardware troubleshooting

The package includes FFmpeg 9.1 with NVENC API 13.0. Install GPU drivers
separately. Check actual encoding, since the FFmpeg encoder list only tells
you what the build supports.

NVIDIA: check nvidia-smi and libnvidia-encode. On a GTX 1050 Ti with driver
580, test hevc_nvenc at 8 and 10 bits. Intel: check the iHD media driver,
oneVPL for QSV, or VA-API. AMD Polaris: use hevc_vaapi at 8 bits with Mesa
RadeonSI and HEVC encoding enabled. AMF needs its runtime. Pascal and Polaris
cannot encode AV1. For AMD or Intel, check vainfo and access to /dev/dri/renderD*.
Do not start NWB as root. To select a different VA-API node, run

    export NWB_VAAPI_DEVICE=/dev/dri/renderD129
    ./check-gpu.sh
    ./nwb-video

The default is renderD128. If bundled tools cannot launch, NWB searches PATH.
To explicitly try a system FFmpeg and FFprobe installed in the same directory:

    NWB_SYSTEM_FFMPEG=1 ./check-gpu.sh
    NWB_SYSTEM_FFMPEG=1 ./nwb-video

System packages may omit HEVC, AV1, subtitles, ass or drawtext. For “Required:
13.1 Found: 13.0”, retry without the override. If the issue persists, include
the relevant lines of gpu-report.txt, GPU model, driver and distribution in
your bug report.

Video2X 6.4.0
Install curl and sha256sum to download the models. Vulkan and permission to run programs from your user configuration directory are required.
