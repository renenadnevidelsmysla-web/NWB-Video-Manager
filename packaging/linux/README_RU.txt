NWB VIDEO 11.2.0 • Linux x86_64 • тестовая сборка

1. Распакуйте архив в домашнюю папку. Откройте терминал в распакованном каталоге.
   Программа работает напрямую под Linux, без Wine, Proton и Windows DLL.
   Нужны рабочий стол X11 или Wayland с XWayland, OpenGL, ALSA, libwayland-client,
   glibc от 2.39. Проверьте:
     uname -m
     ldd --version
     ldd ./nwb-video
   Если есть строки «not found», установите указанные библиотеки.
   ARM, чистый Wayland без XWayland и Alpine с musl этой сборкой не поддерживаются.

2. Установите зависимости (системный ffmpeg нужен только для резервного режима). Выберите только свой дистрибутив.
   Ubuntu 24.04 / Mint 22 / Debian 13
     sudo apt update
     sudo apt install ffmpeg libasound2t64 libwayland-client0 libgl1 libxkbcommon-x11-0 xwayland xdg-utils fontconfig
   Fedora Workstation
     sudo dnf install ffmpeg-free alsa-lib libwayland-client libglvnd-glx libxkbcommon-x11 xorg-x11-server-Xwayland xdg-utils fontconfig
   Arch / EndeavourOS / Manjaro
     sudo pacman -Syu --needed ffmpeg alsa-lib wayland libglvnd libxkbcommon-x11 xorg-xwayland xdg-utils fontconfig
   Для диалогов выбора файлов нужен xdg-desktop-portal с модулем вашего рабочего стола.
   В стандартных GNOME и KDE он обычно уже есть. Для остальных дистрибутивов найдите
   аналогичные пакеты. Используйте свежую полную сборку FFmpeg, с нужными аппаратными кодировщиками.
   Доступные кодеки и фильтры зависят от репозитория. Например, ffmpeg-free может
   не включать H.265. На старых системах некоторые кодировщики AV1 могут отсутствовать.
   Для субтитров нужны фильтры subtitles/ass, для водяных знаков drawtext.

3. Проверьте оборудование и запустите программу без установки:
     chmod +x nwb-video *.sh
     ./check-gpu.sh 2>&1 | tee gpu-report.txt
     ./nwb-video
   Проверка берёт четыре синтетических кадра для каждого режима, личные видео не читает.
   OK означает успешную пробу. Ошибки для отсутствующих видеокарт нормальны.
   В программе откройте выбор кодека и проверку оборудования. При первом запуске
   дождитесь завершения тестов. При нуле рабочих режимов аппаратное сжатие недоступно.
   Копирование видеопотока не требует кодировщика. Программного сжатия на CPU нет.

4. Чтобы добавить программу в меню приложений, выполните БЕЗ sudo:
     ./install.sh
   Для обновления закройте программу и выполните установку из нового архива.
   Для удаления:
     bash ~/.local/opt/nwb-video/uninstall.sh
   Настройки и очередь остаются в каталоге VideoForge внутри ~/.config или XDG_CONFIG_HOME.
   Выключение по завершении очереди требует systemd и разрешения сеанса на выключение.

5. Если видеокарта не видна:
   • NVIDIA — нужен драйвер NVIDIA с библиотекой libnvidia-encode и FFmpeg с NVENC.
     Проверьте nvidia-smi. Не каждая карта умеет кодировать AV1 или 10 бит.
   • Intel — проверьте драйвер Intel Media Driver (iHD), oneVPL для QSV или VA-API.
   • AMD — обычно подходит VA-API с Mesa radeonsi. AMF доступен только при наличии
     соответствующих библиотек и поддержки AMF в FFmpeg.
   • Для Intel/AMD полезна команда vainfo из пакета vainfo или libva-utils.
     Проверьте права на /dev/dri/renderD* в своём сеансе. Не запускайте NWB от root.
     Если нужная карта находится на другом узле, укажите его в том же терминале:
       export NWB_VAAPI_DEVICE=/dev/dri/renderD129
       ./check-gpu.sh
       ./nwb-video
     По умолчанию используется renderD128. Переменная относится только к VA-API.
   • Список «ffmpeg -encoders» показывает возможности сборки FFmpeg. Только удачная
     проба подтверждает, что драйвер и устройство доступны. Если проверка не проходит,
     отправьте тестировщику gpu-report.txt вместе с моделью GPU и версией дистрибутива.

6. Совместимость 11.2.0
   В архиве есть FFmpeg 9.1 с NVENC 13.0. Драйверы GPU ставятся отдельно.
   Для GTX 1050 Ti с драйвером 580 проверьте hevc_nvenc (8 и 10 бит).
   На RX 470/480/570/580 проверьте hevc_vaapi 8 бит, нужен Mesa с HEVC.
   AV1 на этих картах недоступен. Ошибки других производителей ожидаемы.
   При отсутствии рабочих встроенных инструментов программа ищет их в PATH.
   Для явной проверки системной сборки:
     NWB_SYSTEM_FFMPEG=1 ./check-gpu.sh
     NWB_SYSTEM_FFMPEG=1 ./nwb-video
   При ошибке Required: 13.1 Found: 13.0 используйте встроенный комплект.
   Для glibc ниже 2.39 соберите приложение на своей системе с местным FFmpeg.

Video2X 6.4.0
Для загрузки моделей установите curl и sha256sum. Нужны драйвер Vulkan и права запуска файлов в каталоге настроек пользователя.
