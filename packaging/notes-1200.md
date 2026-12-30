## Faster quality and size estimates

- **Quality**, **Optimal** and **Economy** share completed SSIM measurements. Supported FFmpeg builds encode and compare a video sample in one process. If loopback decoding is unavailable, the app automatically uses MP4 samples. The thresholds and 10% CQ reduction are unchanged.
- Conversion now estimates size from short samples spread across the timeline. It takes extra samples for variable content or when the output may be close to the original size. The quick estimate can be less accurate. Select **Detailed size estimate** for the longer analysis. Target-size mode and batch savings checks still use detailed sampling.
- Recent estimates are reused within the session. **Recalculate** requests fresh measurements. Changing the preset while a size estimate runs no longer waits for FFmpeg to exit on the UI thread.

## Ускоренный подбор качества и расчёт размера

- Режимы **«Качество»**, **«Оптимальный»** и **«Экономичный»** используют общие результаты измерений SSIM. Если сборка FFmpeg позволяет, программа кодирует и сравнивает пробу в одном процессе. При несовместимости автоматически используются пробы MP4. Пороги качества и снижение CQ на 10% сохранены.
- Во вкладке «Конвертация» размер оценивается по коротким пробам из разных частей видео. Если битрейт сильно меняется или прогноз близок к размеру исходника, программа проверяет дополнительные фрагменты. Быстрый прогноз может быть менее точным. Для более долгой проверки включите **«Подробная оценка размера»**. Подбор под заданный вес и проверка экономии при массовом сжатии по-прежнему используют подробный расчёт.
- Недавние оценки сохраняются в памяти до выхода. **«Пересчитать»** запускает новые измерения. При смене пресета интерфейс больше не ждёт завершения отменённого расчёта размера.
