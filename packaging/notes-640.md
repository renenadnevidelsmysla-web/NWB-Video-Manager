## Smart Rendering and experimental codecs

In Settings click **↓ FFmpeg** to download the optional GPL build from FFmpeg-Builds on GitHub (199 MiB Windows, 63 MiB Linux). NWB checks SHA-256 before extraction and stores the tools under VideoForge in your user configuration directory. The standard H.265/AV1 tools stay in place. Requires curl and tar, plus certutil on Windows or sha256sum on Linux.

- Enable **Experimental codecs** for hardware H.264 and CPU x264, VP9 (libvpx), H.266 (VVenC). Only working encoders can be selected. VVC playback support varies.
- Use **Copy video** for cuts at keyframes. Enable **Smart Rendering** under it for other cuts. Only partial GOPs are encoded with x264. Complete GOPs are copied. The application decodes the result to check splices before saving. Audio is re-encoded for cuts.
- This first implementation supports unrotated H.264 CFR 8-bit 4:2:0 without embedded subtitles. External soft subtitles can be retimed. For other sources, transitions, effects or failed timing checks, disable Copy video and use full encoding. A short selection may contain no complete GOP.

## Smart Rendering и экспериментальные кодеки

В настройках нажмите **↓ FFmpeg** для загрузки дополнительной GPL-сборки FFmpeg-Builds с GitHub (199 МиБ для Windows, 63 МиБ для Linux). Программа проверит SHA-256 и установит инструменты в каталог VideoForge в настройках пользователя. Штатный комплект для H.265 и AV1 сохранится. Нужны curl, tar и certutil в Windows или sha256sum в Linux.

- «Экспериментальные кодеки» открывают аппаратный H.264 и программные x264, VP9 (libvpx), H.266 (VVenC). Доступность проверяется пробным запуском.
- Для вырезов по ключевым кадрам включите «Копировать видео». Для остальных вырезов дополнительно включите Smart Rendering. Целые группы кадров копируются, неполные кодируются через x264. Звук при монтаже перекодируется. Перед сохранением программа декодирует результат и проверяет тайминги.
- Поддерживается H.264 с постоянной частотой кадров, 8 бит, 4:2:0 без поворота и встроенных субтитров. Для других форматов, эффектов или при ошибке проверки отключите копирование. Короткий фрагмент может целиком потребовать перекодирования.
