use eframe::egui::{self, Vec2};
use serde::{Deserialize, Serialize};
use std::path::Path;
pub fn english()->bool{crate::language::current()!=0}
pub fn pick<'a>(ru:&'a str,en:&'a str)->&'a str{
    if english(){crate::language::translate(en)}else{ru}
}
pub(crate) fn font_scale(ui:&egui::Ui)->f32{
    static BASE:std::sync::OnceLock<f32>=std::sync::OnceLock::new();
    let base=BASE.get_or_init(||egui::TextStyle::Body.resolve(&egui::Style::default()).size);
    egui::TextStyle::Body.resolve(ui.style()).size / *base
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Settings {
    en: bool,
    language: String,
    av1_acknowledged: bool,
    #[serde(skip)]
    av1_started: Option<std::time::Instant>,
    pub reduce_motion: bool,
    pub experimental:bool,
    #[serde(skip)] pub pack:crate::enhance::Pack,
    #[serde(skip)] pub download:crate::extended::Download,
    theme:crate::palette::Theme,

    #[serde(skip)]
    open: bool,
    #[serde(skip)]
    help: bool,
    #[serde(skip)]
    error: bool,
}
impl Settings {
    pub fn load(dir: &Path, ctx: &egui::Context) -> Self {
        if cfg!(test) && std::env::var_os("NWB_SETTINGS_TEST").is_none() {
            return Self::default();
        }
        let mut s: Self = std::fs::read(dir.join("interface.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_else(|| Self {
                language: "en".into(),
                en: true,
                ..Self::default()
            });

        if s.language.is_empty(){s.language=if s.en{"en"}else{"ru"}.into();}
        s.apply(ctx);
        s
    }
    fn apply(&self, ctx: &egui::Context) {
        let code=if self.language.is_empty() && self.en {"en"}else{self.language.as_str()};
        crate::language::set(code);
        crate::language::fonts(ctx,code);
        let mut style=(*ctx.style_of(egui::Theme::Dark)).clone();
        self.theme.install(&mut style);
        style.animation_time=if self.reduce_motion {0.} else {0.16};
        ctx.set_style_of(egui::Theme::Dark,style);

        ctx.request_repaint();
    }
    fn save(&self, dir: &Path) -> anyhow::Result<()> {
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer(&mut tmp, self)?;
        tmp.persist(dir.join("interface.json"))?;
        Ok(())
    }
    pub fn gear(&mut self,ui:&mut egui::Ui){
                let (r, response) = ui.allocate_exact_size(Vec2::splat(34.), egui::Sense::click());
                let p = ui.painter();
                if response.hovered() {
                    p.rect_filled(r, 6., crate::palette::current().hover);
                }
                let c = r.center();
                for i in 0..8 {
                    let d = Vec2::angled(i as f32 * std::f32::consts::FRAC_PI_4);
                    p.line_segment(
                        [c + d * 8., c + d * 13.],
                        egui::Stroke::new(4.5, crate::palette::ink()),
                    );
                }
                p.circle_stroke(c, 7., egui::Stroke::new(5., crate::palette::ink()));
                if response
                    .on_hover_text(pick("Настройки", "Settings"))
                    .clicked()
                {
                    self.open = !self.open
                }
    }
    pub fn show(&mut self, ctx: &egui::Context, dir: &Path) {
        let old = (self.language.clone(),self.reduce_motion,self.theme,self.experimental);
        let mut visible = self.open;
        egui::Window::new(pick("Настройки", "Settings"))
            .id(egui::Id::unique("prefs_window"))
            .open(&mut visible)
            .collapsible(false)
            .resizable(true)
            .default_size([345.,400.]).min_size([330.,190.])
            .vscroll(true)
            .show(ctx, |ui| {
                ui.visuals_mut().override_text_color = Some(crate::palette::ink());
                ui.strong("Язык / Language");
                crate::language::chooser(ui,&mut self.language);
                self.en=self.language=="en";
                self.theme.chooser(ui);
                ui.checkbox(&mut self.experimental,pick("Экспериментальные кодеки","Experimental codecs"));
                ui.checkbox(&mut self.reduce_motion, pick("Отключить анимации интерфейса","Reduce interface motion"));
                ui.separator();
                if ui
                    .button(pick("Что происходит?", "What’s happening?"))
                    .clicked()
                {
                    self.help = true;
                }
                self.download.ui(ui);
                self.pack.ui(ui);
                if self.error {
                    ui.label(pick(
                        "Не удалось сохранить настройки",
                        "Could not save settings",
                    ));
                }
            });
        self.open = visible;
        if old != (self.language.clone(),self.reduce_motion,self.theme,self.experimental) {
            self.apply(ctx);
            self.error = self.save(dir).is_err();
        }
        egui::Window::new(pick("Что происходит?","What’s happening?")).id(egui::Id::unique("quick_help")).open(&mut self.help).collapsible(false).default_width(440.).vscroll(true).show(ctx,|ui|{
            ui.visuals_mut().override_text_color=Some(crate::palette::ink());
            for (i,(ru,en)) in [
             ("Конвертация","Conversion"),
             ("Перетащите видео или папку. Выберите кодек и разрешение по короткой стороне. Чем меньше CQ, тем выше качество и обычно больше файл.","Drop videos or folders. Choose a codec and the short-edge resolution. Lower CQ gives higher quality and usually a larger file."),
             ("Аудио и субтитры","Audio and subtitles"),
             ("Отметьте нужные дорожки, отрегулируйте громкость и задержку. Объединение создаёт одну дорожку. Субтитры можно встроить в изображение или сохранить отдельной дорожкой MP4.","Select tracks, adjust volume and delay, or mix them into one track. Burn subtitles into the picture or keep them as a separate MP4 track."),
             ("Редактирование и сравнение","Editing and comparison"),
             ("Отметьте начало и конец ненужного участка и нажмите «Вырезать». Сравните пробу с оригиналом и примените подходящий CQ.","Mark the start and end of an unwanted section and press Cut. Compare a sample with the original and apply the chosen CQ."),
             ("Очередь и статистика","Queue and statistics"),
             ("Нажмите «Начать обработку». Если очередь пуста, добавятся все импортированные видео. Настройки запоминаются для каждого задания. Во вкладке «Статистика» видны скорость, экономия и история.","Click Start processing. An empty queue will include all imported videos. Each job keeps its settings. Statistics shows speed, space savings and history.")
            ].into_iter().enumerate(){if i%2==0{ui.strong(pick(ru,en));}else{ui.label(pick(ru,en));ui.add_space(5.);}}
        });
    }
}

#[macro_export]
macro_rules! local_format {
    ($ru:literal,$en:literal,[$($name:ident=$key:literal),+] $(,$arg:expr)* $(,)?)=>{
        if $crate::settings::english(){format!($en $(,$arg)*,$($name=$crate::language::translate($key)),+)}else{format!($ru $(,$arg)*)}
    };
    ($ru:literal,$en:literal $(,$arg:expr)* $(,)?)=>{
        if $crate::settings::english(){format!($en $(,$arg)*)}else{format!($ru $(,$arg)*)}
    }
}
pub fn text(original: &str) -> &str {
    if !english() {
        return original;
    }
    let key=match original {
        "Готово. Перетащите видео в окно или нажмите «Добавить видео»." => {
            "Ready. Drop videos here or click Add video."
        }
        "Видео" => "Video",
        "Поиск видео в папках…" => "Scanning folders…",
        "Новых видео не найдено" => "No new videos found",
        "Для просмотра кадров необходимы FFmpeg и ffprobe." => {
            "Preview requires FFmpeg and ffprobe."
        }
        "Загрузка кадров из кэша…" => "Loading cached frames…",
        "Извлечение кадров…" => "Extracting frames…",
        "Сначала добавьте хотя бы одно исходное видео в список." => {
            "Add at least one source video first."
        }
        "Сначала добавьте видео в список источников." => {
            "Add videos to the source list first."
        }
        "Нельзя добавлять задания во время обработки очереди." => {
            "Cannot add jobs while the queue is running."
        }
        "Добавление заданий в очередь завершено." => {
            "Finished adding jobs."
        }
        "В очереди" => "Queued",
        "Ожидает" => "Pending",
        "Нет заданий, ожидающих обработки." => "No pending jobs.",
        "Проверьте кодировщики заданий и дождитесь завершения пробы" => {
            "Check job encoders and wait for the test to finish."
        }
        "Очередь запущена…" => "Queue started…",
        "Запрошена остановка текущего задания…" => {
            "Stopping current job…"
        }
        "Обработка" => "Processing",
        "Обработка очереди завершена." => "Queue finished.",
        "Поток оценки завершился" => "Size estimation stopped",
        "Комплект FFmpeg не найден" => "FFmpeg bundle not found",
        "Примерный размер: добавьте видео" => {
            "Estimated size: add a video"
        }
        "неизвестная ошибка" => "unknown error",
        "Оценка размера приостановлена" => "Estimation paused",
        "Примерный размер: пробное кодирование…" => {
            "Estimated size: test encoding…"
        }
        "Пресет:" => "Preset:",
        "Стандарт" => "Default",
        "Сохранить" => "Save",
        "Сохранить как…" => "Save as…",
        "Удалить" => "Delete",
        "Добавить видео" => "Add video",
        "Добавить папку" => "Add folder",
        "Добавить в очередь" => "Add to queue",
        "Начать обработку" => "Start processing",
        "Остановить" => "Stop",
        "Исходные видео" => "Source videos",
        "Перетащите сюда видео или папки с видео." => {
            "Drop videos or folders here."
        }
        "Список пуст" => "List is empty",
        "Убрать выбранное" => "Remove selected",
        "Очистить список" => "Clear list",
        "Кодек" => "Codec",
        "Проверка оборудования" => "Check hardware",
        "CQ (качество)" => "CQ (quality)",
        "Автоподбор качества" => "Auto quality",
        "Пересчитать" => "Recalculate",
        "Сложность / preset" => "Encoder preset",
        "Параметры источника" => "Source settings",
        "Сохранить метаданные исходника (цвет / 10-bit)" => {
            "Preserve source metadata (color / 10-bit)"
        }
        "Разрешение" => "Resolution",
        "Как в источнике" => "Same as source",
        "Пользовательское" => "Custom",
        "Свой FPS" => "Custom FPS",
        "Аудио" => "Audio",
        "Режим" => "Mode",
        "Сжать в AAC (все дорожки)" => "Encode all tracks to AAC",
        "Копировать без перекодирования (все дорожки)" => {
            "Copy all tracks without re-encoding"
        }
        "Битрейт AAC" => "AAC bitrate",
        "Громкость итоговых дорожек" => "Output volume",
        "Общий таймлайн" => "Timeline",
        "Добавить статичный кадр-превью в начало ролика" => {
            "Add a still preview at the start"
        }
        "Выбрать кадр из 30…" => "Choose from 30 frames…",
        "Кадр не выбран" => "No frame selected",
        "Добавить видео перед началом основного ролика" => {
            "Add intro video"
        }
        "Обзор…" => "Browse…",
        "Добавить видео после конца основного ролика" => {
            "Add outro video"
        }
        "Только если основной ролик длиннее" => {
            "Only if the main video exceeds"
        }
        " мин" => " min",
        "Водяные знаки" => "Watermarks",
        "Добавить водяной знак" => "Add watermark",
        "Изменить" => "Edit",
        "Нет водяных знаков" => "No watermarks",
        "Файлы и сохранение" => "Output files",
        "Папка результата" => "Output folder",
        "Сохранять в исходную папку" => "Save in source folder",
        "Сохранять даты создания и изменения исходного файла" => {
            "Preserve file creation and modification dates"
        }
        "Удалить исходное видео после успешного кодирования" => {
            "Delete source video after successful encoding"
        }
        "Режим массового сжатия" => "Batch compression",
        "Пробная оценка перед кодированием. Результат сохраняется только если фактически меньше оригинала." => {
            "Estimate first. Save the output only if it is smaller than the original."
        }
        "Хорошо помогает при сжатии огромного числа файлов – если итоговый файл будет весить больше оригинала, то сжатие не будет происходить" => {
            "Skip compression if the estimated output is larger than the original."
        }
        "Имя файла" => "File name",
        "Префикс" => "Prefix",
        "Суффикс" => "Suffix",
        "Оборудование" => "Hardware",
        "Добавьте видео, затем выберите для него файл ASS или SRT." => {
            "Add a video, then select an ASS or SRT file."
        }
        "Импорт ASS / SRT" => "Import ASS / SRT",
        "Субтитры" => "Subtitles",
        "Убрать субтитры" => "Remove subtitles",
        "Субтитры не выбраны. Перетащите файл ASS или SRT в окно." => {
            "No subtitles. Drop an ASS or SRT file here."
        }
        "Экспорт" => "Export",
        "Файл субтитров относится к выбранному видео. Режим и оформление общие для текущего набора. Время отсчитывается от начала основного видео." => {
            "Subtitles are linked to the selected video. Style and mode apply to this batch. Timing starts at the main video."
        }
        "Убрать выбранные из очереди" => "Remove selected jobs",
        "Очистить завершённые" => "Clear finished",
        "Повторить ошибки и остановленные" => {
            "Retry failed and stopped jobs"
        }
        "Ошибка" => "Error",
        "Остановлено" => "Stopped",
        "Выключить ПК после успешного завершения" => {
            "Shut down PC after successful completion"
        }
        "Пресет" => "Preset",
        "Статус" => "Status",
        "Прогресс" => "Progress",
        "Результат / ошибка" => "Result / error",
        "Показать исходный файл" => "Show source file",
        "Показать итоговый файл" => "Show output file",
        "Воспроизвести" => "Play",
        "Очередь пуста. Добавьте исходные видео и нажмите «Добавить в очередь»." => {
            "Queue is empty. Add videos and click Add to queue."
        }
        "Новый пресет" => "New preset",
        "Название пресета:" => "Preset name:",
        "Создать" => "Create",
        "Отмена" => "Cancel",
        "Введите название пресета." => "Enter a preset name.",
        "Пресет с таким названием уже существует." => {
            "This preset name already exists."
        }
        "Удалить пресет" => "Delete preset",
        "Нельзя удалить последний пресет." => {
            "Cannot delete the last preset."
        }
        "Параметры водяного знака" => "Watermark settings",
        "Текст" => "Text",
        "Файл шрифта" => "Font file",
        "Выбрать .ttf/.otf…" => "Choose .ttf/.otf…",
        "Шрифт" => "Font",
        "Непрозрачность" => "Opacity",
        "Видимость за один показ" => "Display duration",
        " сек" => " s",
        "Размер шрифта (для 1080p)" => "Font size (1080p)",
        "Положение" => "Position",
        "Слева сверху" => "Top left",
        "Справа сверху" => "Top right",
        "Слева снизу" => "Bottom left",
        "Справа снизу" => "Bottom right",
        "По центру" => "Center",
        "Обводка" => "Outline",
        "Чёрная обводка текста" => "Black text outline",
        "Толщина обводки" => "Outline thickness",
        "Размер шрифта, толщина обводки и отступ масштабируются относительно короткой стороны кадра (база 1080p). Позиции и fade сохраняются в пресете." => {
            "Font size, outline and margin scale with the short edge (1080p reference). Position and fade are saved in the preset."
        }
        "Введите текст водяного знака." => "Enter watermark text.",
        "Выбор кадра превью" => "Select preview frame",
        "Выберите один из 30 кадров, равномерно взятых со всей длительности исходного видео. Кадр станет статичным превью в самом начале итогового ролика." => {
            "Choose one of 30 evenly spaced frames for a still preview at the start of the output video."
        }
        "Использовать выбранный кадр" => "Use selected frame",
        "Ошибка обхода папки" => "Folder scan failed",
        "Нет доступных кодировщиков. В меню кодека откройте «Проверка оборудования»." => {
            "No available encoders. Select Check hardware in the codec menu."
        }
        "Выберите видео и импортируйте один файл субтитров." => {
            "Select a video and import one subtitle file."
        }
        "Проверить заново" => "Check again",
        "Конвертация" => "Conversion",
        "Редактирование" => "Editing",
        "Сравнение" => "Compare",
        "Очередь" => "Queue",
        "Статистика" => "Statistics",
        "Проверка…" => "Checking…",
        "Добавьте видео во вкладке «Конвертация»" => {
            "Add a video in Conversion"
        }
        "Добавьте видео для редактирования." => {
            "Add a video to edit."
        }
        "максимальная скорость" => "maximum speed",
        "очень быстро" => "very fast",
        "быстро" => "fast",
        "баланс" => "balanced",
        "качество / скорость" => "quality / speed",
        "высокое качество" => "high quality",
        "максимальное качество" => "maximum quality",
        "Исходник" => "Source",
        "Нет ffprobe" => "ffprobe not found",
        "Нет списка потоков" => "Stream list unavailable",
        "Нет FFmpeg" => "FFmpeg not found",
        "Нет каталога" => "Directory not found",
        "Не удалось сохранить. Выберите новое имя файла" => {
            "Could not save. Choose a different file name."
        }
        "Аудиодорожки" => "Audio tracks",
        "Добавить озвучку" => "Add voice-over",
        "Аудио и видео" => "Audio and video",
        "В файле нет звука" => "No audio in this file",
        "Сбросить настройки" => "Reset settings",
        "Экспорт без звука" => "Export without audio",
        "Включите дорожки для экспорта. Положительная задержка сдвигает звук позже, отрицательная — раньше." => {
            "Enable tracks for export. Positive delay moves audio later, negative delay moves it earlier."
        }
        "В файл" => "Include",
        "Основная" => "Default",
        "Слушать" => "Listen",
        "Извлечь без перекодирования" => "Extract without re-encoding",
        "Извлечение…" => "Extracting…",
        "Убрать" => "Remove",
        "Задержка" => "Delay",
        " мс" => " ms",
        "Громкость" => "Volume",
        " дБ" => " dB",
        "Нормализация" => "Normalize",
        "Обработка звука требует AAC. Извлечение сохраняет исходный поток без эффектов." => {
            "Audio processing requires AAC. Extraction keeps the original stream without effects."
        }
        "Массовая обработка папок и фильтры" => {
            "Batch folders and filters"
        }
        "Сохранить структуру в выбранной папке вывода" => {
            "Preserve folder structure in the output folder"
        }
        "Пропускать уже обработанные файлы с теми же настройками" => {
            "Skip files already processed with the same settings"
        }
        "Пропустить кодеки" => "Skip codecs",
        "Пропустить битрейт видео" => "Skip video bitrate",
        "до" => "up to",
        "от" => "from",
        " кбит/с" => " kbps",
        "0 — выкл." => "0 — off",
        "Неподдерживаемый тип видео" => "Unsupported video type",
        "Не удалось открыть видео" => "Could not open video",
        "Готово" => "Done",
        "Неверный файл шрифта" => "Invalid font file",
        "Не найдено семейство шрифта" => "Font family not found",
        "Недопустимые символы в названии шрифта" => {
            "Invalid characters in font name"
        }
        "Снизу слева" => "Bottom left",
        "Снизу по центру" => "Bottom center",
        "Снизу справа" => "Bottom right",
        "По центру слева" => "Middle left",
        "По центру справа" => "Middle right",
        "Сверху слева" => "Top left",
        "Сверху по центру" => "Top center",
        "Сверху справа" => "Top right",
        "Чтение" => "Reading",
        "Введите имя" => "Enter a name",
        "Пресет субтитров" => "Subtitle preset",
        "Применить…" => "Apply…",
        "Классический" => "Classic",
        "Крупный" => "Large",
        "Компактный" => "Compact",
        "Название" => "Name",
        "Обновить" => "Update",
        "Пресет сохранён" => "Preset saved",
        "Пресет удалён" => "Preset deleted",
        "Файл TTF / OTF…" => "TTF / OTF file…",
        "Шрифты" => "Fonts",
        "Отвязать файл" => "Unlink file",
        "Установленные" => "Installed",
        "Поиск" => "Search",
        "Файл шрифта не найден. Выберите его заново." => {
            "Font file missing. Select it again."
        }
        "Проба прервана" => "Sample cancelled",
        "Выйти из полноэкранного режима  (Esc)" => {
            "Exit full screen (Esc)"
        }
        "Начало" => "Start",
        "Перейти" => "Go",
        "Введите время внутри видео в секундах или ЧЧ:ММ:СС" => {
            "Enter a time in seconds or HH:MM:SS within the video"
        }
        "−10 с" => "−10 s",
        "+10 с" => "+10 s",
        "Длина пробы" => "Sample length",
        " с" => " s",
        "Сложность кодирования" => "Encoder preset",
        "Скорость" => "Speed",
        "Качество" => "Quality",
        "Баланс" => "Balance",
        "Качество (CQ)" => "Quality (CQ)",
        "Меньше CQ — выше качество" => "Lower CQ gives higher quality",
        "Дополнительные варианты CQ  ±" => "More CQ options  ±",
        "Одна проба" => "One sample",
        "Отмена…" => "Cancelling…",
        "Подготовка следующего фрагмента…" => {
            "Preparing next segment…"
        }
        "Подготовка пробы…" => "Preparing sample…",
        "Отменить" => "Cancel",
        "Ожидание кодировщика и свободной очереди" => {
            "Waiting for the encoder and queue"
        }
        "Повторить" => "Retry",
        "Автопроба без монтажа и наложений" => {
            "Auto sample without edits or overlays"
        }
        "Применить CQ" => "Apply CQ",
        "Во весь экран" => "Full screen",
        "Оригинал  |  Проба     Перетащите границу" => {
            "Original / Sample     Drag the divider"
        }
        "Масштаб" => "Zoom",
        "Конец должен быть позже начала." => "End must be after start.",
        "Оставьте хотя бы один фрагмент видео." => {
            "Keep at least one video segment."
        }
        "Пропускать вырезанное" => "Skip cuts",
        "Исходная шкала · красным отмечены вырезы" => {
            "Source timeline · cuts shown in red"
        }
        "Фрагмент" => "Segment",
        "Задать начало" => "Set start",
        "Задать конец" => "Set end",
        "Вырезать" => "Cut",
        "Вырезы применятся к новым заданиям очереди. Исходный файл сохраняется." => {
            "Cuts apply to new queue jobs. The source is preserved."
        }
        "Вернуть" => "Restore",
        "Вернуть все фрагменты" => "Restore all segments",
        "Нет в сборке FFmpeg" => "Missing from FFmpeg build",
        "Истекло время проверки" => "Test timed out",
        "Проба кодирования 1280 × 720 • 30 к/с" => {
            "Test encode 1280 × 720 • 30 fps"
        }
        "Кодировщик" => "Encoder",
        "8 бит" => "8-bit",
        "10 бит" => "10-bit",
        "Доступен" => "Available",
        "Сбой" => "Failed",
        "Недоступен" => "Unavailable",
        "Обработка остановлена пользователем" => "Stopped by user",
        "Ошибка чтения stdout" => "Could not read stdout",
        "Ошибка чтения stderr" => "Could not read stderr",
        "Не удалось проверить энкодер FFmpeg" => {
            "Could not check FFmpeg encoder"
        }
        "Энкодер найден в сборке FFmpeg. Поддержка конкретной видеокартой проверится пробным запуском кодирования." => {
            "Encoder found. GPU support will be verified by a test encode."
        }
        "Не удалось запустить FFmpeg для извлечения превью" => {
            "Could not launch FFmpeg to extract preview"
        }
        "После вырезания не осталось кадров" => {
            "No frames remain after cuts"
        }
        "Не удалось создать временную папку" => {
            "Could not create temporary folder"
        }
        "В итоговом MP4 не найдена дорожка субтитров" => {
            "Subtitle track missing from output MP4"
        }
        "Оценка остановлена" => "Estimation stopped",
        "Не удалось создать папку оценки" => {
            "Could not create estimate folder"
        }
        "Некорректная оценка размера" => "Invalid size estimate",
        "Проба не содержит видео" => "Sample contains no video",
        "Не удалось прочитать прогресс FFmpeg" => {
            "Cannot read FFmpeg progress"
        }
        "Не удалось прочитать ошибки FFmpeg" => "Cannot read FFmpeg errors",
        "Не удалось дождаться завершения FFmpeg" => {
            "Could not wait for FFmpeg"
        }
        "FFmpeg завершился, но итоговый MP4 не был создан." => {
            "FFmpeg exited without producing an MP4."
        }
        "Начало за пределами видео" => "Start is outside the video",
        "Пустая проба" => "Empty sample",
        "Пропущено" => "Skipped",
        "Данные NVIDIA недоступны" => "NVIDIA data unavailable",
        "Очередь завершена" => "Queue complete",
        "Отменить выключение" => "Cancel shutdown",
        "Не удалось выключить компьютер" => "Could not shut down PC",
        "Очередь остановлена" => "Queue stopped",
        "Расчёт времени…" => "Estimating time…",
        "Получение данных…" => "Reading sensors…",
        "Кодирование" => "Encoding",
        "Скорость кодирования, кадр/с" => "Encoding speed, fps",
        "За всё время" => "All time",
        "Сэкономлено" => "Saved",
        "Увеличение" => "Increase",
        "История обработки и ошибок" => "Encoding and error history",
        "Нет завершённых заданий" => "No completed jobs",
        "Звук недоступен" => "Audio unavailable",
        "Нет кадров. Проверьте файл и комплект FFmpeg 4.4" => {
            "No frames. Check the file and FFmpeg bundle."
        }
        "Конец видео" => "End of video",
        "Загрузка…" => "Loading…",
        "Добавьте видео" => "Add video",
        "Пауза" => "Pause",
        "Играть" => "Play",
        "Выкл. звук" => "Mute",
        "Вкл. звук" => "Unmute",
        "Максимальное качество" => "Maximum quality",
        "Оптимальный" => "Balanced",
        "Экономичный" => "Economy",
        "Под размер" => "Target size",
        "Свой SSIM" => "Custom SSIM",
        "Свой VMAF" => "Custom VMAF",
        "Не удалось измерить качество" => "Quality measurement failed",
        "Нет оценки качества" => "Quality unavailable",
        "Текущая короткая сторона меньше 480. Выберите «Только CQ» или задайте не менее 480p." => {
            "Short edge below 480. Choose CQ only or set at least 480p."
        }
        "Подбор отменён" => "Search cancelled",
        "Нет проб" => "No samples",
        "Анализ остановлен" => "Analysis stopped",
        "Только CQ" => "CQ only",
        "CQ и разрешение до 480p" => "CQ and resolution down to 480p",
        " МБ" => " MB",
        "Расчёт веса по прикидкам, не точный показатель" => {
            "Approximate file size"
        }
        "Подобрать" => "Find settings",
        "Цель не достигнута" => "Target not reached",
        "Применить рекомендованный" => "Apply recommendation",
        "Применить" => "Apply",
        "Для ленты нужен FFmpeg 4.5 с cropdetect" => {
            "Timeline requires FFmpeg with cropdetect"
        }
        "Таймлайн исходника" => "Source timeline",
        "Анализ кадров и звука…" => "Analyzing frames and audio…",
        "Построить ленту и звуковую волну" => {
            "Build thumbnails and waveform"
        }
        "−1 кадр" => "−1 frame",
        "+1 кадр" => "+1 frame",
        "Метка разделения" => "Split point",
        "Добавить части в очередь" => "Add parts to queue",
        "Обрезка краёв, пиксели" => "Crop edges, pixels",
        "Слева" => "Left",
        "Справа" => "Right",
        "Сверху" => "Top",
        "Снизу" => "Bottom",
        "Убрать чёрные полосы" => "Remove black bars",
        "Для автообрезки постройте ленту" => {
            "Build thumbnails for automatic cropping"
        }
        "Поворот" => "Rotation",
        "По горизонтали" => "Horizontal",
        "По вертикали" => "Vertical",
        "Сбросить изображение и скорость" => "Reset picture and speed",
        "Объединение" => "Join videos",
        "Добавить ролики после основного" => "Append videos",
        "В очередь добавляется основной ролик со списком склейки" => {
            "The main video and appended clips will be queued together"
        }
        "Выше" => "Move up",
        "Нужен файл ASS или SRT" => "ASS or SRT file required",
        "Неполный UTF-16" => "Incomplete UTF-16",
        "Пересохраните субтитры в UTF-8" => "Save subtitles as UTF-8",
        "Не найдено реплик" => "No cues found",
        "Нет Start" => "Missing Start",
        "Нет End" => "Missing End",
        "Неполная строка Dialogue" => "Incomplete Dialogue line",
        "Нет времени SRT" => "Missing SRT time",
        "Неверная строка времени SRT" => "Invalid SRT time",
        "Нет конца SRT" => "Missing SRT end",
        "Проверьте пустые строки между репликами SRT" => {
            "Check blank lines between SRT cues"
        }
        "Нет реплик в пределах основного видео" => {
            "No cues within main video"
        }
        "Нет реплик в пределах видео" => "No cues within video",
        "Нет каталога шрифта" => "Missing font directory",
        "Проверьте название шрифта" => "Check font name",
        "Хардсабы · MP4" => "Burn in · MP4",
        "Софтсабы · MP4" => "Soft subtitles · MP4",
        "Заменить базовые стили ASS" => "Override base ASS styles",
        "Переносить текст исходной дорожки" => {
            "Wrap original subtitles"
        }
        "Символов в строке" => "Characters per line",
        "0 — без ограничения. Перенос по словам." => {
            "0 — unlimited. Wrap at word boundaries."
        }
        "Отдельная отключаемая дорожка. Оформление SRT зависит от плеера." => {
            "Separate switchable track. SRT style depends on the player."
        }
        "Используются стили, расположение и эффекты из ASS." => {
            "Using ASS styles, positions and effects."
        }
        "Встроенные теги реплик могут перекрывать базовый стиль." => {
            "Inline tags can override the base style."
        }
        "Начертание" => "Font style",
        "Жирный" => "Bold",
        "Курсив" => "Italic",
        "Подч." => "Underline",
        "Зачёркивание" => "Strikethrough",
        "Цвет текста" => "Text color",
        "Непрозрачность субтитров, %" => "Subtitle opacity, %",
        "Размер" => "Size",
        "Межбуквенный интервал" => "Letter spacing",
        "Привязка" => "Alignment",
        "Отступ по вертикали" => "Vertical margin",
        "Отступ по бокам" => "Side margins",
        "Ширина, %" => "Width, %",
        "Высота, %" => "Height, %",
        "Поворот, °" => "Rotation, °",
        "Цвет обводки" => "Outline color",
        "Цвет тени" => "Shadow color",
        "Тень" => "Shadow",
        "Непрозрачность тени, %" => "Shadow opacity, %",
        "Сбросить оформление" => "Reset style",
        "FFmpeg не найден" => "FFmpeg not found",
        "FFprobe не найден" => "ffprobe not found",
        "Уже обработано" => "Already processed",
        "Пробное кодирование: оценка размера…" => {
            "Sample encode: estimating size…"
        }
        "Исходник изменился во время оценки; обработка отменена." => {
            "Source changed during estimation. Job cancelled."
        }
        "Кодирование…" => "Encoding…",
        "Исходник изменился во время обработки; результат не сохранён." => {
            "Source changed during encoding. Output discarded."
        }
        " (исходник удалён)" => " (source deleted)",
        " (исходник сохранён: изменён или совпадает с результатом)" => {
            " (source retained: modified or matches output)"
        }
        "по прогнозу экономии нет, кодирование пропущено" => {
            "estimated savings are zero, skipping"
        }
        "итоговый файл не меньше исходника, результат отклонён" => {
            "output is not smaller, discarded"
        }
        _ => return original,
    };
    crate::language::translate(key)
}

#[test]
fn language_and_scale_round_trip() {
    // Exercise the process-wide language switch without changing other UI tests.
    if std::env::var_os("NWB_SETTINGS_TEST").is_none() {
        let run = std::process::Command::new(std::env::current_exe().unwrap())
            .env("NWB_SETTINGS_TEST", "1")
            .args(["--exact", "settings::language_and_scale_round_trip"])
            .status()
            .unwrap();
        assert!(run.success());
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let ctx = egui::Context::default();
    {
        let mut prefs = Settings {
            en: true, reduce_motion:true,

            ..Default::default()
        };
        prefs.save(dir.path()).unwrap();
        prefs = Settings::load(dir.path(), &ctx);
        assert!(english());
        assert!(prefs.reduce_motion);
        assert_eq!(text("Конвертация"), "Conversion");
        assert_eq!(text("Добавить папку"), "Add folder");
        assert_eq!(text("Остановлено"), "Stopped");
        assert_eq!(
            crate::local_format!("Заданий: {}","{nwb_part0} {}",[nwb_part0="Jobs:"], 5),
            "Jobs: 5"
        );
        prefs.open = true;
        prefs.help = true;
        for _ in 0..3 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                prefs.show(ui.ctx(), dir.path())
            });
            out.textures_delta.clear();
        }
        assert_eq!(ctx.zoom_factor(),1.);
        for (key,base) in egui::Style::default().text_styles{
            assert_eq!(ctx.global_style().text_styles[&key].size,base.size);
        }
    }
    Settings::default().apply(&ctx);
    assert_eq!(text("Аудио"), "Аудио");
}

#[test]
fn six_theme_preferences() {
    use crate::palette::Theme::*;
    let old: Settings=serde_json::from_str(r#"{"en":true,"reduce_motion":true}"#).unwrap();
    assert_eq!(old.theme,Blue);
    let ctx=egui::Context::default();
    ctx.set_theme(egui::Theme::Dark);
    let dir=tempfile::tempdir().unwrap();
    for theme in [Blue,Purple,Green,Pastel,Russian,Ukrainian] {
        let prefs=Settings{theme,..Default::default()};
        prefs.save(dir.path()).unwrap();
        let restored:Settings=serde_json::from_slice(&std::fs::read(dir.path().join("interface.json")).unwrap()).unwrap();
        assert_eq!(restored.theme,theme);
        restored.apply(&ctx);
        assert_eq!(ctx.global_style().visuals.dark_mode,theme!=Pastel);
        assert_eq!(ctx.global_style().visuals.text_color(),crate::palette::ink());
    }
    Settings::default().apply(&ctx);
}

#[test]
fn language_menu_and_reload(){
    if std::env::var_os("NWB_SETTINGS_TEST").is_none(){
        let run=std::process::Command::new(std::env::current_exe().unwrap())
            .env("NWB_SETTINGS_TEST","1").args(["--exact","settings::language_menu_and_reload"]).status().unwrap();
        assert!(run.success());
        return;
    }
    let dir=tempfile::tempdir().unwrap();
    let ctx=egui::Context::default();
    let first = Settings::load(dir.path(), &ctx);
    assert_eq!(first.language, "en");
    assert_eq!(crate::language::current(), crate::language::index("en"));
    assert_eq!(text("Добавить папку"), "Add folder");
    for (legacy, expected) in [(false, "ru"), (true, "en")] {
        std::fs::write(dir.path().join("interface.json"),
            serde_json::json!({"en": legacy}).to_string()).unwrap();
        assert_eq!(Settings::load(dir.path(), &ctx).language, expected);
    }
    for (i,(code,title)) in crate::language::OPTIONS.into_iter().enumerate(){
        let prefs=Settings{language:code.to_owned(),..Default::default()};
        prefs.save(dir.path()).unwrap();
        let mut prefs=Settings::load(dir.path(),&ctx);
        assert_eq!(crate::language::current(),i);
        assert_eq!(prefs.language,code);
        assert!(crate::local_format!("Заданий: {}","{nwb_part0} {}",[nwb_part0="Jobs:"],42).contains("42"));
        assert_eq!(text("файл_007.mkv"),"файл_007.mkv");
        prefs.open=true;
        for turn in 0..4 {
            let mut out=ctx.run_ui(egui::RawInput{screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,Vec2::new(1000.,720.))),..Default::default()},|ui|prefs.show(ui.ctx(),dir.path()));
            out.textures_delta.clear();
            if turn==3 {assert!(out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==title)),"{code}");}
        }
    }
}

impl Settings {
    fn av1_remaining(&mut self, selected:bool, now:std::time::Instant)->Option<u64>{
        if self.av1_acknowledged || (!selected && self.av1_started.is_none()){return None}
        let start=*self.av1_started.get_or_insert(now);
        Some(5u64.saturating_sub(now.saturating_duration_since(start).as_secs()))
    }
    pub fn av1_notice(&mut self,ctx:&egui::Context,dir:&Path,selected:bool){
        let Some(left)=self.av1_remaining(selected,std::time::Instant::now()) else{return};
        if left>0 {ctx.request_repaint_after(std::time::Duration::from_millis(100));}
        let response=egui::Modal::new(egui::Id::unique("first-av1")).show(ctx,|ui|{
            ui.set_width(410.);
            ui.heading(egui::RichText::new(pick("Совместимость AV1","AV1 compatibility")).color(crate::palette::ink()));
            ui.add_space(6.);
            ui.label(egui::RichText::new(pick(
                "AV1 может дать меньший файл при том же качестве, но выигрывает у H.265 не всегда. Его поддерживает меньше устройств, особенно среди старых телевизоров и телефонов. Если видео предназначено для другого устройства, проверьте, сможет ли оно воспроизвести AV1.",
                "AV1 can save space at similar quality, but it does not always outperform H.265. Fewer devices support it, especially older TVs and phones. Check AV1 playback on the target device."
            )).size(15.).color(crate::palette::ink()));
            ui.add_space(8.);
            let label=if left==0 {"OK".to_owned()}else{format!("OK  ({left})")};
            ui.add_enabled(left==0,egui::Button::new(label).min_size(egui::vec2(98.,34.))).clicked()
        });
        if left==0 && (response.inner || ctx.input(|i|i.key_pressed(egui::Key::Escape))) {
            self.av1_acknowledged=true;
            self.av1_started=None;
            if self.save(dir).is_err(){self.error=true;}
            ctx.request_repaint();
        }
    }
}

#[test]
fn av1_countdown_and_persistence(){
    let mut s=Settings::default();
    let t=std::time::Instant::now();
    assert_eq!(s.av1_remaining(false,t),None);
    assert_eq!(s.av1_remaining(true,t),Some(5));
    assert_eq!(s.av1_remaining(false,t+std::time::Duration::from_millis(4999)),Some(1));
    assert_eq!(s.av1_remaining(true,t+std::time::Duration::from_secs(5)),Some(0));
    let dir=tempfile::tempdir().unwrap();
    s.av1_acknowledged=true;
    s.save(dir.path()).unwrap();
    let mut restored:Settings=serde_json::from_slice(&std::fs::read(dir.path().join("interface.json")).unwrap()).unwrap();
    assert_eq!(restored.av1_remaining(true,t),None);
}

#[test]
fn av1_modal_click_guard(){
    let ctx=egui::Context::default();
    let dir=tempfile::tempdir().unwrap();
    let mut s=Settings::default();
    let frame=|s:&mut Settings,events|{
        let mut out=ctx.run_ui(egui::RawInput{events,..Default::default()},|ui|s.av1_notice(ui.ctx(),dir.path(),true)); out.textures_delta.clear(); out
    };
    let click=|s:&mut Settings|{
        for _ in 0..3 {let _=frame(s,vec![]);}
        let out=frame(s,vec![]);
        let pos=out.shapes.iter().find_map(|sh|match &sh.shape{
            egui::Shape::Text(t) if t.galley.text().starts_with("OK")=>Some(t.pos+t.galley.size()*0.5),
            _=>None
        }).unwrap();
        for pressed in [true,false]{
            let _=frame(s,vec![egui::Event::PointerMoved(pos),egui::Event::PointerButton{pos,button:egui::PointerButton::Primary,pressed,modifiers:Default::default()}]);
        }
    };
    click(&mut s);
    assert!(!s.av1_acknowledged);
    s.av1_started=Some(std::time::Instant::now()-std::time::Duration::from_secs(6));
    click(&mut s);
    assert!(s.av1_acknowledged);
}
