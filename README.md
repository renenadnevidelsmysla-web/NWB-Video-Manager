<div align="center">
  <img src="assets/icons/heart.png" width="92" height="92" alt="">
  <h1>NWB Video Manager</h1>
  <p>GPU video compression, editing, audio tracks and subtitles</p>
  <p>6.2.3 · Windows x64 · Linux x86_64 (beta) · Rust + FFmpeg</p>
  <a href="https://github.com/renenadnevidelsmysla-web/NWB-Video-Manager/releases/latest">Download</a> ·
  <a href="#start">Quick start</a> · <a href="#requirements">System requirements</a> ·
  <a href="https://github.com/renenadnevidelsmysla-web/NWB-Video-Manager/issues">Report a problem</a>
</div>

NWB Video Manager can compress a folder of videos, trim a highlight or add a voice track and subtitles to a movie. Compare a short sample with the original before encoding the whole file. If you only need to change audio or add switchable subtitles, use **Copy video** to keep the original video stream.

## Choose a download

| Package | Best for | Getting started |
| --- | --- | --- |
| Windows Setup | Regular use | Run the installer and choose a folder and shortcuts. |
| Windows Portable | Running without installation | Extract the entire ZIP and run `nwb-video.exe`. Keep the DLLs and FFmpeg tools together. |
| Linux beta | Native use without Wine or Proton | Extract the tar.gz and follow the [Linux instructions](packaging/linux/README_EN.txt). |

All three downloads include FFmpeg and FFprobe. Choose a source archive only if you plan to build the program yourself.

<a id="start"></a>

## Quick start

1. Drag files or a folder into **Conversion**. NWB searches subfolders too.
2. For a first compression test, select **H.265** and **Auto**. Check the estimated size and compare a sample.
3. Choose an output folder and click **Start processing**. An empty queue takes all imported videos with your current settings. If the queue already contains jobs, review them first.

| Goal | Setting |
| --- | --- |
| Reduce file size | Try H.265. Move the quality slider right to raise quality. Lower CQ usually means a larger file. |
| Try AV1 | Check that the GPU can encode it and the destination device can play it. Size savings vary by source. |
| Add voice-over or switchable subtitles | Use **Copy video** and **Soft subtitles · MKV**. |
| Show subtitles in every player | Clear **Copy video** and choose **Burn in · MP4**. This changes the video frames. |

## Common tasks

- **Archive videos.** Preserve folder structure, filter by codec and bitrate, skip finished files and avoid estimated size increases. Auto quality can keep the resolution or reduce it while preserving aspect ratio. Restore the queue and check savings in Statistics.
- **Edit a clip.** Trim or cut segments and add an intro or outro. Reduce microphone noise and loud peaks independently of the game audio. Name tracks, listen together, then export separately or mix down.
- **Prepare subtitles.** Import ASS or SRT, insert cues at the playhead, adjust timing, export SRT or replace a subtitle track in an MKV copy. For burned-in text, configure font, alignment, outline and shadow.

<a id="requirements"></a>

## System requirements

Compression requires a hardware H.265 or AV1 encoder. Playback support alone is insufficient. Version 6.2.3 does not offer CPU video encoding.

| Component | Minimum target | Recommended |
| --- | --- | --- |
| CPU | x86-64, 4 cores, Skylake or Zen 1 | x86-64, 6 cores, Alder Lake or Zen 3 |
| Memory | 8 GB | 12 GB |
| Graphics | GTX 1050 Ti, RX 560 or UHD 730 | RTX 4060, RX 7600 or Arc B570 |
| Display | 1920 × 1080 | 1920 × 1080 or higher |
| Storage | 256 GB SATA SSD | 512 GB NVMe SSD |

Windows 10 or 11 x64. Linux requires x86_64, glibc 2.39+, X11 or XWayland, OpenGL and ALSA. See [Linux setup](packaging/linux/README_EN.txt) for packages and the system FFmpeg override.

| GPU | Windows | Linux |
| --- | --- | --- |
| NVIDIA | NVENC | NVENC |
| Intel | QSV | QSV or VA-API |
| AMD | AMF | VA-API or AMF |

**Encoder unavailable?** Open **Check hardware** in the codec menu. Check 8-bit and 10-bit results separately. Try H.265 if AV1 is unavailable. A successful 720p test does not guarantee every output size. On Linux, run `bash check-gpu.sh 2>&1 | tee gpu-report.txt` in the extracted folder. Failures for absent GPUs are expected. Include your GPU, driver, OS and relevant test lines in an [issue](https://github.com/renenadnevidelsmysla-web/NWB-Video-Manager/issues).

## Documentation

[User guide](README_EN.md) · [Linux installation](packaging/linux/README_EN.txt) · [Build and packaging](packaging/BUILD_EN.txt)

Russian copies are included as `README.ru.md`, `README_RU.md` and `packaging/linux/README_RU.txt`.
