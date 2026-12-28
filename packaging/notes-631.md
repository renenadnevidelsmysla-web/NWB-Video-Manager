Fixes a Linux FFmpeg 9.1 stall when combining delayed external audio with playback speed changes. Includes the 6.3.0 updates below.

## Video, chapters and subtitles

- Copy video now blocks incompatible edits and offers to switch to encoding. Queued exports use MP4 with fast start. MKV input remains supported.
- Import multiple ASS/SRT files per video. Burn them together or keep separate MP4 text tracks. MP4 text may lose ASS styling and does not support bitmap subtitles.
- Jump to chapters in the player. Preserve metadata keeps chapter timings unless editing or adding an intro, outro or preview frame.
- Preset changes retain preview selections. Buttons visibly depress when pressed.

[User guide](https://github.com/renenadnevidelsmysla-web/NWB-Video-Manager/blob/v6.3.1/README_EN.md) · [Linux beta](https://github.com/renenadnevidelsmysla-web/NWB-Video-Manager/blob/v6.3.1/packaging/linux/README_EN.txt)

## Русский

Исправлено зависание FFmpeg 9.1 в Linux при изменении скорости видео с задержанной внешней озвучкой. Включены все изменения 6.3.0.

- «Копировать видео» предупреждает о несовместимости с монтажом. Отключите копирование, чтобы применить правки. Экспорт в MP4 с быстрым стартом, чтение MKV сохранено.
- Несколько ASS/SRT за один проход. Хардсабы вшиваются вместе, софтсабы сохраняются отдельными дорожками. MP4 может изменить оформление ASS и не поддерживает графические субтитры mov_text.
- В плеере доступны главы. При сохранении метаданных исходные тайминги переносятся без монтажа и заставок. При изменениях появится предупреждение.
- Выбор превью сохраняется при смене пресета. Добавлен эффект нажатия кнопок.
