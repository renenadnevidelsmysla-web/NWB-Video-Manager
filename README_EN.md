# NWB Video Manager 11.2.0 — User guide

## New in 11.2.0

**Conversion → Upscaling streams** appears when the resolution increases. Choose **1** to use the previous single-stream path. **2** lets two copies of the spatial model process different frames on the same GPU. RIFE runs once on consecutive frames. Video and audio tracks are assembled in order. Only one video in the queue runs at a time.

**Auto** defaults to one stream. It tries two with NVENC when a single NVIDIA GPU reports at least 8,000 MiB total and 6,144 MiB free via nvidia-smi. The model's untrimmed output must fit within 4K (up to 4096 × 2160 pixels in area, including portrait). A 1440p source scaled 2× exceeds this limit even if the final file is 2160p. Manual **2** can also be used with other Vulkan GPUs. It uses more memory. Short clips and unsupported dimensions use one stream.

The queue reports the stream count. **2 → 1** indicates a retry after an early failure. Compare **1** and **2** on the same clip to check performance. The queue refreshes encoding speed between percentage changes. The model package is unchanged.

## Frame selection

- For 1080p24 to 4K60, NWB selects the 60 frames per second to keep before upscaling. This saves about one in six upscale operations. Cuts and playback speed changes retain the original timing path.
- RIFE and the upscaler now pass uncompressed frames through memory pipes. On multi-GPU systems NWB prefers a discrete Vulkan device and tries to match the vendor of the hardware encoder. Existing Video2X models still work.

## Conversion settings

- Choose **Quality**, **Optimal** (default) or **Economy** above the codec. Moving the slider switches to manual CQ. For advanced options, open **Auto quality** in Comparison.
- Resolution and FPS are limited by the smallest short edge and lowest frame rate among the imported videos. **Source** preserves each file’s own values. To increase either setting, open **Settings → Upscaling and higher FPS** and download the optional [Video2X 6.4.0 package](https://github.com/k4yt3x/video2x/releases/tag/6.4.0). NWB checks the SHA-256 digest before extraction. No video is uploaded.
- Choose **Standard** (Real-CUGAN) or **For anime** (Real-ESRGAN animevideov3) in Conversion. RIFE generates frames automatically when you request higher FPS. The models process the main video at export. Comparison samples, CQ tests and size estimates use ordinary scaling and frame conversion, so estimates can differ from the final output.
- AI export uses Vulkan and 8-bit SDR. Use constant frame rate footage. Frames pass through memory pipes. No full-length intermediate videos are written. Reserve space for the output file in the destination folder.
- **Improve compression** enables Weighted Prediction automatically for NVENC H.264 and HEVC with B-frames disabled. AV1 NVENC retains adaptive B-frames.
- Resize the preview frame picker, hardware report and settings vertically. The thumbnail grid adjusts to the available space.

## 10.0.1 — protecting originals

With deletion enabled, NWB decodes both the original and the encoded file to check for errors. This takes additional time. The final file must reopen successfully before deletion. Keep a backup of irreplaceable videos.

The crosses remove list entries only. Completed jobs show input and output sizes, saved bytes and percentage. The summary uses the combined sizes of results matching the current filters.

## New in 10.0

- **Project** saves a local `.nwb` file with **Ctrl+S** and opens it with **Ctrl+O**. It contains paths, export settings, applied subtitles, audio adjustments, cuts, split marks, visual effects and cover choices. Keep your video, audio, font and intro/outro files. The project does not embed those files, undo history, unsaved text drafts or the job queue. Its size limit is 128 MB. Open trusted files only. You can locate moved source videos before replacing the workspace. Deleting originals is disabled on project load.
- Select a file once to use it across Conversion, Audio, Subtitles, Editing, Comparison and automatic quality. The search box accepts file or folder names. **Queue this video only** adds one job. Regular batch actions keep import order. The output card shows the planned destination. An existing name gets a number at export.
- **Editing** supports undo and redo for the last 64 changes per video. Press **I** and **O** to set the range. **Keep only selection** retains earlier cuts inside that range. Use **Ctrl+Z** and **Ctrl+Y** to reverse or restore changes. In the player, **Space** toggles playback, **M** toggles sound, the arrows seek five seconds and comma or period step one nominal frame.
- **Find subtitles for all videos** scans adjacent files and shows matches for review. For `clip.mp4`, names such as `clip.srt`, `clip.ru.ass` and `clip.en.sdh.srt` work. Exact matches take priority. Duplicate video stems in the same folder are skipped.
- **Queue** filters by status and searches paths, presets and messages. Right-click a job to move it to the front, copy the result or retry a failed job. **Stop after this file** finishes the current job and leaves the rest ready to resume with **Start processing**. Clearing completed jobs preserves failures. Review deletion at launch. Shared inputs are kept within a run.

## Installation and first launch

On Windows 10 or 11 x64, run Setup to choose an installation folder and shortcuts, or extract the entire Portable ZIP to a writable folder and run `nwb-video.exe`. Close the application before updating. Keep the FFmpeg tools, DLLs and licenses together. If upgrading from a much older package, extract a fresh full release. Older FFmpeg builds may lack the ASS and SRT output formats, SubRip encoder or audio filters.

For Linux x86_64, extract the archive and read `README_EN.txt` in the same directory. The Linux package includes its own FFmpeg and FFprobe. Use `./install.sh` without sudo to add the application to your menu.

English is selected on first launch. Open the gear in the upper right to change language, color theme or animation preferences. The language menu lists each language by its own name, including Ўзбекча for Uzbek. Existing preferences are preserved. User-entered text, filenames and diagnostic messages from external tools keep their original language.

The first time you select AV1, read the compatibility warning. After five seconds, confirm it with OK or Esc. Your choice is stored in `interface.json`.

## Process your first video

1. Drag a clip into **Conversion** or click **Add video**. Use **Add folder** to scan subfolders. Wait for the scan to finish.
2. Select an available H.265 encoder. Try **Optimal** for an initial quality setting. For audio or subtitle changes only, select **Copy video** instead.
3. Choose an output folder and check your settings. **Start processing** adds all imported videos if the queue is empty. If jobs already exist, it uses their saved settings. The bottom bar shows progress on every tab.

### Keep the original video stream

Enable **Copy video** before queuing the job. Add a voice-over and choose audio tracks under **Audio**. For selectable text, use **Soft subtitles · MP4**. The resulting MP4 retains the main video stream and compatible text subtitles. External and processed audio is encoded to AAC.

Clear **Copy video** to apply video effects, burn in subtitles, add intros, outros or watermarks, or compress the video. Size-based batch compression and source deletion do not apply in copy mode.

## Quality and comparison

Moving the slider to the right raises quality. CQ ranges from 51 on the left to 1 on the right. Lower values usually increase file size. Compare equivalent samples on the same encoder. The rating above the slider is an estimate.

Choose **Quality**, **Optimal** (default) or **Economy** above the codec. Moving the slider switches to manual CQ. For advanced options, open **Auto quality** in Comparison.

- **CQ only** keeps the selected dimensions. The resolution search also tries smaller short edges of 2160, 1440, 1080, 720 and 480 pixels while preserving aspect ratio. Below 480 pixels use CQ only.
- Maximum quality, optimal and economy target SSIM values of 0.985, 0.960 and 0.920. You can set a custom SSIM or VMAF threshold. Measurements compare 8-bit YUV 4:2:0 frames, so inspect HDR and 10-bit footage manually.
- A binary search finds the highest tested CQ meeting the quality threshold. The recommendation favors the smallest estimated result. For a size target, it seeks the lowest tested CQ within budget and favors higher resolution.
- Quality uses one or two unedited samples up to three seconds long. Smaller frames are scaled back for comparison. Size estimates include edits, additional clips, sound and subtitles. Target-size mode measures size alone. One MB in this calculation is 1,048,576 bytes. The estimate cannot guarantee a hard limit.

Cancel a long search if needed. If a target is missed, that result cannot be applied. Preview the selected sample next to the original before committing a large batch.

## Folders, queue and recovery

To preserve subfolders, choose an output directory outside the source tree, clear **Save in source folder** and open the batch folder options. For example, importing D:\Series into E:\Output keeps Season 1 under E:\Output\Series. Disable manual preview selection when processing a large uniform batch.

Filters are captured when a job enters the queue. Separate codec names with commas, for example `hevc, av1`. Bitrate thresholds use video kbps and include the boundary. A zero threshold or unknown bitrate lets the video pass. The duplicate check uses history, source path, size, modification time, job settings and the expected output size. The optional savings check skips files unlikely to shrink.

Right-click a queue row to locate a source or output. Double-click to play the output when available, otherwise the source. Jobs run sequentially. After a crash, choose **Start processing**. Completed jobs are tracked and interrupted files restart from the beginning. Retry failed or manually stopped jobs first.

Windows keeps `queue.json` and `history.jsonl` under %APPDATA%\VideoForge. Linux uses VideoForge in the user configuration directory. These files can contain private paths and subtitle text. Avoid concurrent instances sharing a queue.

Automatic shutdown applies to one run. Errors or cancellation prevent shutdown. After success, cancel within 60 seconds or close NWB to stop the countdown.

### Statistics

NVIDIA sensors depend on the driver and nvidia-smi. The Statistics tab samples them every two seconds when available. The chart keeps up to 240 speed readings. Time remaining is less reliable for clips of very different lengths. Savings compare input and output sizes of successful jobs. Retries and split parts count separately. Later file deletions do not change this total. Hover over history entries for details.

## Audio

Select a source, then edit its tracks in the scrolling list. **Listen** solos a track. **Listen to all** previews enabled tracks together, including external audio, delays and effects. Conversion plays the first original track. Preview selection and the default output track are independent.

Select **Include** for each track to export. Clearing every track makes a silent video. Removing the default track promotes the first remaining track. An external file can supply multiple audio streams and must remain accessible until processing ends. The queue captures settings per source.

- Enter a name, or clear it to restore the technical label. Separate exports store title and handler_name metadata. MP4 players vary in how they show it.
- For a game clip, leave game audio unchanged. Try 12 dB noise reduction, −3 dB gain and a −6 dBFS compressor ceiling on the microphone. Adjust while listening together.
- Noise reduction uses afftdn at 1–30 dB. Optional normalization comes next, then gain, then the compressor. The compressor limits peaks from −24 to 0 dBFS before AAC encoding, without automatic makeup gain. Noise reduction and peak limiting start disabled.
- Positive delay moves audio later. Negative delay skips the beginning. Delay is measured in milliseconds before speed changes. Cuts and playback speed affect the main segment. Intro sound goes to the main track.
- Single-pass loudnorm defaults to −16 LUFS. Export measures the assembled track while preview uses the current excerpt. Gain applied afterward can change the final loudness.
- To mix down, select at least two tracks and enable **Mix audio tracks**. Each track is processed before mixing. A final limiter controls peaks. The result is one stereo AAC track at 48 kHz. Leave mixing off to keep individual names and streams.

Compatible unedited internal audio can be copied. Filters and external voice-overs use AAC. **Extract without re-encoding** saves a single unmodified stream as Matroska Audio (.mka) if supported. Choose a new filename.

## Subtitles

Select the video to inspect embedded tracks by language, title and codec. Import ASS or SRT for external subtitles. Choose font, alignment, outline and shadow for burned-in text. ASS styles and inline tags can override defaults.

- **Extract** saves ASS or SRT. MP4 mov_text and WebVTT convert to SRT and can lose styling. Other compatible streams can be saved as .mks. PGS and VobSub images are not converted to editable text.
- **Remove from copy** creates an MP4 without the selected track. Open the result and repeat to remove another.
- **Edit** opens text and timestamps. Keep ASS headers and styles intact and edit Dialogue lines. **Replace in MP4 copy** replaces the selected track and puts its replacement last.
- **Create SRT** starts a blank script. Pause at a phrase, insert a three-second cue, replace the placeholder and adjust the end. Separate cues with blank lines. **Export SRT** writes a standalone file.
- **Apply** adds the draft to the current video. Import several SRT or ASS files together or drag them onto the window. All listed files are exported. Select a row to put it first or use × to remove it. Soft subtitles use one mov_text stream per file. ASS styling may change. Burning renders all listed files together, so check the preview for overlapping text.
- MP4 cannot carry every source stream. Image subtitles require a different workflow. Keep your original if a player cannot display the output.

## Chapters and preview

Choose **Chapters** in the player to jump to a chapter. Enable **Preserve metadata** to keep chapters on an unchanged timeline. Edits, intro, outro and a leading preview frame cause a warning and omit chapters. Switching presets keeps the selected frame for each loaded source.

Extraction and editing share a temporary cache for up to eight text tracks per pass. The first read of a large file can take time. Save drafts before closing and choose a new output name.

## Editing

1. The editor follows the active video selected above the tabs’ content. Set start and end on the original timeline, then cut unwanted material. Frame stepping pauses playback and uses nominal FPS. Variable frame rate makes the step approximate.
2. Build thumbnails and the waveform to see ten previews and the first audio track. Click the strip to seek. Check automatic black-bar detection and adjust crop edges manually. Edges round to even coordinates.
3. Cropping precedes rotation and mirroring. Main clip speed ranges from 0.5× to 2× and audio follows it. Speed changes and joins re-encode sound. Scene markers remain tied to source time.
4. To split, place markers and add parts to the queue. Click a marker time to remove it. Jobs use _part01, _part02 and so on. Cuts are preserved, empty parts skipped and enabled intros applied to each part. Avoid adding the whole clip again.
5. To join, append clips in the editor, reorder them and queue the main clip. Appended clips fit inside the main frame before the outro. Missing audio becomes silence. The main video determines track count. Individual edits and external subtitles from appended clips do not carry over. Preview shows only the main clip.
6. Split and join are separate operations. Both disable source deletion and single-source savings checks. Session edits are copied into queued jobs. Speed changes adjust subtitle cue boundaries but leave internal ASS effect timers unchanged.

## Building and checking

See the [build guide](https://github.com/renenadnevidelsmysla-web/NWB-Video-Manager/blob/v11.2.0/packaging/BUILD_EN.txt). Translation keys in assets/i18n/ui.json are English. Each row has 13 translated entries in the order after Russian and English in src/language.rs. Keep language codes stable and verify font coverage.

After building, use a short disposable clip to test both automatic quality modes, copy mode, subtitles, separate and mixed audio, queue recovery and a vertical output. Confirm that your GPU supports the selected mode before running a large batch.

## Smart Rendering and experimental codecs

In Settings click **↓ FFmpeg** to download the optional GPL build from FFmpeg-Builds on GitHub (199 MiB Windows, 63 MiB Linux). NWB checks SHA-256 before extraction and stores the tools under VideoForge in your user configuration directory. The standard H.265/AV1 tools stay in place. Requires curl and tar, plus certutil on Windows or sha256sum on Linux.

- Enable **Experimental codecs** for hardware H.264 and CPU x264, VP9 (libvpx), H.266 (VVenC). Only working encoders can be selected. VVC playback support varies.
- Use **Copy video** for cuts at keyframes. Enable **Smart Rendering** under it for other cuts. Only partial GOPs are encoded with x264, x265 or libaom-av1 according to the source. Complete GOPs are copied. The application decodes the result to check splices before saving. Audio is re-encoded for cuts.
- Supported sources are H.264, HEVC and AV1, 8 or 10 bits, 4:2:0 or 4:2:2, with constant frame rate, closed GOPs, no rotation and no embedded subtitles. External soft subtitles can be retimed. For other sources, transitions, effects or failed timing checks, disable Copy video and use full encoding. A short selection may contain no complete GOP.
