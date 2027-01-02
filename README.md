<div align="center">
<img src="assets/icons/heart.png" width="92" height="92" alt="">
<h1>NWB Video Manager</h1>
<p><strong>GPU-accelerated video compression, editing, audio tracks, and subtitles</strong></p>
<p>12.1.0 &nbsp; · &nbsp; Windows x64 &nbsp; · &nbsp; Linux x86_64 (beta) &nbsp; · &nbsp; Rust + FFmpeg</p>
<p>
<a href="https://github.com/renenadnevidelsmysla-web/NWB-Video-Manager/releases"><strong>Download the application</strong></a>
&nbsp; · &nbsp; <a href="#start">Quick Start</a>
&nbsp; · &nbsp; <a href="#requirements">System Requirements</a>
&nbsp; · &nbsp; <a href="https://github.com/renenadnevidelsmysla-web/NWB-Video-Manager/issues">Report a Bug</a>
</p>
</div>

---

**NWB Video Manager** helps you compress any number of videos at your preferred quality level, prepare gaming clips, or add audio tracks and subtitles to movies. Before processing, you can compare different quality settings using a sample clip. If you are only changing the audio or adding toggleable subtitles, the original video can be preserved without re-encoding.

## Output formats in 12.1.0

Choose **MP4**, **GIF** or **MKV** above the codec on the Conversion tab. MP4 stays the default for existing projects and queues. The output folder now sits below encoder complexity. The resolution list adds **576p** and **360p**.

- **MP4 and MKV** support video encoding, stream copy, audio processing and text subtitles. Selectable text tracks use mov_text in MP4 and ASS in MKV.
- **GIF → Compact** saves a silent H.265 video in an `.mp4` file. CQ ranges from 28 to 51, with Optimal and Economy available. The destination service decides whether it accepts HEVC and loops the clip.
- **GIF → Animated GIF** creates a looping `.gif` image on the CPU, up to 50 fps. It streams frames directly, merges identical frames and stores changed regions. No HEVC encoder or CQ setting is needed.

Both animation modes cap the shorter side at 720 pixels, preserve proportions and skip audio and subtitles. The original stays on disk. Switch back to MP4 or MKV to use your tracks again.

## Version 10.0

Save an editing session as a local `.nwb` project, switch the active clip across tabs, undo individual edits and match subtitles to a folder of videos. Search the queue or stop after the current file. See [the guide](README_EN.md) for shortcuts and project contents.

## Which version to download

Visit the [Releases](https://github.com/renenadnevidelsmysla-web/NWB-Video-Manager/releases) page and choose the version that suits your needs.


<a id="start"></a>

## Quick Start

English is selected on first launch. Use the gear menu to switch languages. Your saved preference is preserved.

1. Drag and drop a file or folder onto the **"Conversion"** tab. The program will automatically detect videos, including those in subfolders.
2. Select a mode in [the user guide](README_EN.md). For your first compression attempt, try using **H.265** and the **"Auto"** button.
3. Check the output folder and click **"Start Processing."** If the queue is empty, the program will add all imported videos using the current settings. If there are already tasks in the queue, check the **"Queue"** tab first.

> [!TIP]
> **A lower CQ value results in higher quality** and a larger file size. When configuring manually, move the slider to the right to increase quality. Note that the same CQ value may yield different results depending on the encoder used.

<a id="requirements"></a>

## System Requirements

Standard encoding uses H.265 or AV1 hardware. Experimental CPU encoders are also available.

| Component | Minimum | Recommended |
| --- | --- | --- |
| Processor | x86-64, 4-core Skylake or Zen 1 | x86-64, 6-core Alder Lake or Zen 3 |
| RAM | 8 GB | 12 GB |
| Graphics | GTX 1050 Ti; AMD Radeon RX 560; Intel UHD 730 | RTX 4060; AMD RX 7600; Intel ARC B570 |
| Display | 1920 × 1080 | 1920 × 1080 or higher |
| Storage | 256 GB SATA SSD | 512 GB NVMe SSD |


**Windows** — Windows 10 or 11 (x64). **Linux** — x86_64, glibc 2.39 or later, X11 or Wayland with XWayland, OpenGL, ALSA, bundled FFmpeg 9.1 and FFprobe (set `NWB_SYSTEM_FFMPEG=1` to use system-installed versions). [Installation commands for popular distributions](packaging/linux/README_EN.txt).

<details>
<summary><strong>What to do if an encoder is unavailable?</strong></summary>

Open the hardware check tool from the codec selection menu. Review the results for your desired color depth. If H.265 is available but AV1 is missing, try using H.265 instead.

On Linux, open a terminal in the extracted folder and run:

```bash
bash check-gpu.sh 2>&1 | tee gpu-report.txt
```

The script will test encoders using synthetic frames. Errors related to missing hardware components are expected. If a required mode fails the check, please include your GPU model, OS version, driver version, and the relevant lines from the report when submitting an [issue](https://github.com/renenadnevidelsmysla-web/NWB-Video-Manager/issues).

</details>

## Documentation

[User guide](README_EN.md) · [Installation on Linux](packaging/linux/README_EN.txt) · [Building and Packaging Releases](packaging/BUILD_EN.txt)

## Smart Rendering and experimental codecs

In Settings click **↓ FFmpeg** to download the optional GPL build from FFmpeg-Builds on GitHub (199 MiB Windows, 63 MiB Linux). NWB checks SHA-256 before extraction and stores the tools under VideoForge in your user configuration directory. The standard H.265/AV1 tools stay in place. Requires curl and tar, plus certutil on Windows or sha256sum on Linux.

- Enable **Experimental codecs** for hardware H.264 and CPU x264, VP9 (libvpx), H.266 (VVenC). Only working encoders can be selected. VVC playback support varies.
- Use **Copy video** for cuts at keyframes. Enable **Smart Rendering** under it for other cuts. Only partial GOPs are encoded with x264, x265 or libaom-av1 according to the source. Complete GOPs are copied. The application decodes the result to check splices before saving. Audio is re-encoded for cuts.
- Supported sources are H.264, HEVC and AV1, 8 or 10 bits, 4:2:0 or 4:2:2, with constant frame rate, closed GOPs, no rotation and no embedded subtitles. External soft subtitles can be retimed. For other sources, transitions, effects or failed timing checks, disable Copy video and use full encoding. A short selection may contain no complete GOP.
