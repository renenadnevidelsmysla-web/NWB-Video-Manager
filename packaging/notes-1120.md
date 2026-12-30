## Parallel upscaling

- Choose **Auto**, **1** or **2** under **Upscaling streams** in Conversion. Two workers process independent frames on the same GPU. RIFE keeps the original frame sequence. Identical consecutive frames can reuse the previous result. No intermediate video files.
- Auto tries two streams with NVENC on one NVIDIA GPU with at least 8,000 MiB total and 6,144 MiB free, for model output up to 4K. Two streams use more memory. Speed gains vary by GPU and video.
- The queue shows the actual stream count and refreshes FPS between percentage changes. **2 → 1** marks a retry after a startup failure. Existing Video2X models work without another download.

## Параллельный апскейл

- При повышении разрешения в «Конвертации» доступны **Потоки апскейла** с вариантами **Авто**, **1** и **2**. Два процесса увеличивают разные кадры на одной видеокарте. RIFE сохраняет порядок исходных кадров. Для полностью одинаковых соседних кадров можно использовать предыдущий результат. Промежуточные видео на диск не записываются.
- Авто пробует два потока при NVENC на одной видеокарте NVIDIA с объёмом от 8 000 МиБ и свободной памятью от 6 144 МиБ, если разрешение на выходе модели не превышает 4K. Потребление памяти возрастает, прирост скорости зависит от видеокарты и материала.
- Очередь показывает фактическое число потоков и обновляет скорость между изменениями процента готовности. **2 → 1** означает повторный запуск после ошибки на старте. Заново скачивать модели Video2X не нужно.
