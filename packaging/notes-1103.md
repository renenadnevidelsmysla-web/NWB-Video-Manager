## Windows Video2X streaming fix

Fixes invalid EBML headers when using interpolation or upscaling. Windows uses local named pipes for Video2X output. Frames stay in memory and existing model installations are reused. The queue includes upstream error details when available.

## Исправление интерполяции и апскейла в Windows

Исправлена ошибка чтения заголовка EBML при передаче кадров от Video2X. В Windows используются локальные именованные каналы без промежуточных видео на диске. Повторно скачивать модели не нужно. Если Video2X сообщает причину ошибки, она отображается в очереди.
