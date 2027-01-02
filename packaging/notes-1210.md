## Output formats

Choose **MP4**, **GIF** or **MKV** above the codec on the Conversion tab. MP4 stays the default for existing projects and queues. The output folder now sits below encoder complexity. The resolution list adds **576p** and **360p**.

- **MP4 and MKV** support video encoding, stream copy, audio processing and text subtitles. Selectable text tracks use mov_text in MP4 and ASS in MKV.
- **GIF → Compact** saves a silent H.265 video in an `.mp4` file. CQ ranges from 28 to 51, with Optimal and Economy available. The destination service decides whether it accepts HEVC and loops the clip.
- **GIF → Animated GIF** creates a looping `.gif` image on the CPU, up to 50 fps. It streams frames directly, merges identical frames and stores changed regions. No HEVC encoder or CQ setting is needed.

Both animation modes cap the shorter side at 720 pixels, preserve proportions and skip audio and subtitles. The original stays on disk. Switch back to MP4 or MKV to use your tracks again.

## Форматы экспорта

Выберите **MP4**, **GIF** или **MKV** над кодеком во вкладке «Конвертация». В старых проектах и очередях сохранится MP4. Выбор папки теперь находится сразу под сложностью кодирования. В список разрешений добавлены **576p** и **360p**.

- **MP4 и MKV** поддерживают кодирование, копирование видеопотока, обработку звука и текстовые субтитры. Отключаемые субтитры сохраняются в mov_text для MP4 и в ASS для MKV.
- **GIF → Компактный** сохраняет видео H.265 без звука в файле `.mp4`. Доступны CQ от 28 до 51, «Оптимальный» и «Экономичный». Поддержка HEVC и автоматический повтор зависят от площадки.
- **GIF → Обычный GIF** создаёт зацикленное изображение `.gif` на процессоре с частотой до 50 кадров/с. Кадры передаются напрямую, одинаковые объединяются, а при частичных изменениях записывается только изменившаяся область. Кодировщик HEVC и настройка CQ не нужны.

В обоих режимах анимации короткая сторона ограничена 720 пикселями с сохранением пропорций. Звук и субтитры отключены, исходник остаётся на диске. Вернитесь к MP4 или MKV, чтобы снова использовать свои дорожки.
