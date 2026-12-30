## Faster combined interpolation and upscaling

- For 24 → 60 FPS, RIFE still generates 72 frames per second. NWB now selects 60 of them before upscaling, saving about 17% of the upscaler's work on long clips. Total speedup depends on the system. Cuts and speed changes keep the previous timing path.
- RIFE and both upscalers pass uncompressed frames through memory pipes, avoiding intermediate FFV1 compression and decoding. The models and output quality settings stay the same.
- NWB prefers a discrete Vulkan GPU for both stages. Existing Video2X installations work without another download.

## Ускорение интерполяции с апскейлом

- При переходе с 24 до 60 FPS RIFE по-прежнему генерирует 72 кадра в секунду. Теперь программа отбирает 60 из них до апскейла. На длинных роликах это сокращает работу апскейлера примерно на 17%. Общий прирост зависит от компьютера. При вырезании фрагментов и изменении скорости сохранён прежний порядок расчёта таймингов.
- RIFE и оба апскейлера передают кадры через память без промежуточного сжатия и распаковки FFV1. Модели и настройки качества остались прежними.
- Для обоих этапов программа предпочитает дискретную видеокарту с Vulkan. Заново скачивать Video2X не нужно.
