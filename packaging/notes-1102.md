## Video2X disk usage fix

RIFE, Real-CUGAN and Real-ESRGAN now stream video frames through memory pipes directly to the encoder. This removes the full-length raw and lossless files in the system temporary directory. The output folder still needs space for the final file. Interrupted exports stop the processing stages. Existing model installations can be reused.

## Исправление записи на системный диск

RIFE, Real-CUGAN и Real-ESRGAN передают кадры через каналы в памяти прямо в кодировщик. Промежуточные видео в системной временной папке больше не создаются. В папке назначения нужно место для итогового файла. При отмене экспорта останавливаются все этапы обработки. Скачивать модели заново не нужно.
