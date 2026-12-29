## NWB Video Manager 10.0

- **Projects** — save your current workspace with Ctrl+S and open it with Ctrl+O. Reconnect moved source videos before loading. Keep the original media alongside the project.
- **Unified clip selection** — search by filename or folder and work on the same clip across tabs. Queue one clip or use the existing batch actions. Check the planned destination and estimated savings before exporting.
- **Editing** — 64 steps of undo and redo per clip, I/O range marks, Keep only selection, keyboard playback and frame stepping. The built-in Linux media runtime can now generate the storyboard and waveform without cropdetect.
- **Subtitles** — find adjacent SRT and ASS files for an entire set of videos and review the matches before applying them.
- **Queue** — search and filter, prioritize one job, copy diagnostics, retry individual failures or stop after the current file. Finished-job cleanup keeps errors. The application asks before deleting originals and protects inputs used by several jobs in the same run.
- **Performance** — visible queue rows are rendered on demand. The player reuses unchanged media information on seeks. Each successful encoder check is reused within a queue run.

[User guide](https://github.com/renenadnevidelsmysla-web/NWB-Video-Manager/blob/v10.0.0/README_EN.md) · [Build guide](https://github.com/renenadnevidelsmysla-web/NWB-Video-Manager/blob/v10.0.0/packaging/BUILD_EN.txt)

Choose Setup or Portable for Windows x64, or the Linux x86_64 beta archive. Extended FFmpeg remains optional for Smart Rendering and experimental CPU encoders.

## Русский

- Сохранение и открытие проектов .nwb через Ctrl+S и Ctrl+O. Перемещённые исходники можно найти заново. Медиафайлы храните отдельно.
- Общий выбор ролика для вкладок и автоподбора, поиск по папке и имени, добавление одного видео в очередь, показ пути результата и ожидаемой экономии места.
- Отмена и повтор до 64 правок на ролик, выделение клавишами I и O, команда «Оставить только выделенное», покадровый просмотр и перемотка с клавиатуры. Исправлено построение ленты и звуковой волны в Linux.
- Поиск соседних SRT и ASS для всех видео с проверкой совпадений перед импортом.
- Поиск и фильтры очереди, приоритет задания, копирование ошибки, повтор отдельного задания и остановка после текущего файла. Удаление исходников требует подтверждения. Файлы, повторно используемые в одном запуске, остаются на диске.
- Для длинной очереди отрисовываются только видимые строки. Плеер повторно использует сведения о неизменённом файле при перемотке. Проверки доступности кодировщика кэшируются на время обработки очереди.
