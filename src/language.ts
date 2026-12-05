import {chinese} from './language-zh';
export type Language='en'|'ru'|'zh-CN';
export type LanguageSetting=Language|'system';

const english:Record<string,string>={
 "В очереди": "Queued",
 "Подготовка": "Preparing",
 "Загрузка": "Downloading",
 "Обработка": "Processing",
 "Приостановлено": "Paused",
 "Отменено": "Cancelled",
 "Готово": "Done",
 "Ошибка": "Error",
 "Загрузки": "Downloads",
 "История": "History",
 "Настройки": "Settings",
 "Основная навигация": "Main navigation",
 "Папка загрузок": "Downloads folder",
 "Добавить загрузку": "Add a download",
 "Новая загрузка": "New download",
 "Добавить ссылки": "Add links",
 "Ссылка на видео или аудио": "Video or audio link",
 "Ссылки на видео": "Video links",
 "Получить предпросмотр": "Get preview",
 "Предпросмотр первой ссылки": "Preview the first link",
 "Формат": "Format",
 "Видео · исходный": "Video · Original",
 "Видео · MP4": "Video · MP4",
 "Аудио · исходное": "Audio · Original",
 "Аудио · MP3": "Audio · MP3",
 "Аудио · M4A": "Audio · M4A",
 "Качество": "Quality",
 "Лучшее качество": "Best quality",
 "Добавить": "Add",
 "Очередь": "Queue",
 "Сохранённое": "Saved",
 "Приостановить очередь": "Pause queue",
 "Продолжить очередь": "Resume queue",
 "Очистить готовые": "Clear completed",
 "Фильтр загрузок": "Download filter",
 "Все": "All",
 "В работе": "Active",
 "Готовые": "Completed",
 "Ошибки": "Errors",
 "Найти загрузку": "Find a download",
 "Поиск по названию или источнику": "Search by title or source",
 "Источник не сообщил доступные варианты.": "The source did not list available formats.",
 "Выбор задаёт предел качества и режим MP4 либо исходный формат. Размер видеопотока не включает отдельную звуковую дорожку.": "Choose a quality limit and either MP4 or the original format. Video stream sizes do not include separate audio.",
 "Размер неизвестен": "Unknown size",
 " · без звука": " · no audio",
 "Добавлено в приостановленную очередь. Нажмите «Продолжить очередь».": "Added to the paused queue. Select Resume queue to continue.",
 "Получаем название и обложку…": "Getting the title and thumbnail…",
 "Ссылку всё равно можно добавить.": "You can still add the link.",
 "Не найден комплект движков. Восстановите папку resources рядом с приложением.": "Download engines not found. Restore the resources folder next to the app.",
 "Ничего не найдено": "No results",
 "История пуста": "No history",
 "Нет загрузок": "No downloads",
 "Попробуйте другой запрос или фильтр.": "Try a different search or filter.",
 "Завершённые загрузки появятся здесь.": "Completed downloads appear here.",
 "Добавьте ссылку, чтобы начать загрузку.": "Add a link to start downloading.",
 "Приостановить": "Pause",
 "Продолжить": "Resume",
 "Отменить": "Cancel",
 "Повторить": "Retry",
 "Открыть файл": "Open file",
 "Показать в папке": "Show in folder",
 "Скачать заново": "Download again",
 "Удалить запись": "Remove entry",
 "Аудио": "Audio",
 "Лучшее": "Best",
 "Папка сохранения": "Save folder",
 "Новые задачи используют эту папку.": "New downloads use this folder.",
 "Выбрать": "Choose",
 "Одновременные загрузки": "Simultaneous downloads",
 "Сколько видео скачивать одновременно.": "How many videos to download at the same time.",
 "Скорость одной загрузки": "Speed limit per download",
 "КиБ/с. Ноль — без ограничения.": "KiB/s. Zero means unlimited.",
 "Имена файлов": "File names",
 "ID источника защищает от совпадений названий.": "Source IDs prevent duplicate names.",
 "Название + ID": "Title + ID",
 "Дата + название + ID": "Date + title + ID",
 "Доступ к YouTube": "YouTube access",
 "Cookies YouTube": "YouTube cookies",
 "Необязательно. Файл cookies.txt из вашей сессии YouTube.": "Optional. A cookies.txt file from your YouTube session.",
 "Не выбран": "Not selected",
 "Выбрать файл": "Choose file",
 "Отключить cookies YouTube": "Disable YouTube cookies",
 "Внешний вид": "Appearance",
 "Оформление": "Theme",
 "Как в системе": "System default",
 "Светлое": "Light",
 "Тёмное": "Dark",
 "Параметры загрузки применяются к новым задачам.": "Download settings apply to new tasks.",
 "Сохранить": "Save",
 "Настройки сохранены": "Settings saved",
 "Откройте приложение через Flow.": "Open Flow from the Start menu or the desktop shortcut.",
 "Обслуживание": "Maintenance",
 "Загрузчик видео": "Download engine",
 "Проверяем установленную версию…": "Checking installed version…",
 "Загрузчик обновляется вместе с Flow.": "The download engine is updated with Flow.",
 "Обновления поддержки сайтов · yt-dlp nightly": "Site compatibility updates · yt-dlp nightly",
 "Проверить обновления": "Check for updates",
 "Обновить": "Update",
 "Вернуть предыдущую": "Restore previous version",
 "Временные файлы": "Temporary files",
 "Считаем размер…": "Calculating size…",
 "Временные": "Temporary",
 "Обложки": "Thumbnails",
 "Можно очистить": "Reclaimable",
 "Очистка удаляет остатки отменённых задач и неиспользуемые обложки. Готовые файлы и данные для продолжения сохраняются.": "Clears leftovers from cancelled tasks and unused thumbnails. Keeps completed files and anything needed to resume downloads.",
 "Пересчитать": "Recalculate",
 "Очистить ненужное": "Clean up",
 "Загружаем и проверяем обновление…": "Downloading and verifying the update…",
 "Возвращаем предыдущую версию…": "Restoring the previous version…",
 "Удаляем ненужные временные файлы…": "Removing unused temporary files…",
 "Проверяем…": "Checking…",
 "Предыдущая версия восстановлена.": "Previous version restored.",
 "Загрузчик обновлён.": "Download engine updated.",
 "Можно установить новую версию.": "An update is available.",
 "Установлена актуальная версия.": "You are up to date.",
 "Скачайте проверенные компоненты по ссылкам на странице релиза и выберите папку с четырьмя EXE.": "Get the verified components from the release page, then select the folder containing the four EXE files.",
 "Flow скачает проверенные компоненты с официальных страниц (около 101 МБ). Это нужно только один раз.": "Flow downloads verified components from their official publishers (about 101 MB). This is only needed once.",
 "Скачать и установить компоненты": "Download and install components",
 "Скачиваю компоненты…": "Downloading components…",
 "Проверяю и подключаю компоненты…": "Verifying and connecting components…",
 "Подключить компоненты": "Connect components",
 "Компоненты подключены.": "Components connected.",
 "Язык интерфейса": "Interface language",
 "Русский": "Russian",
 "Английский": "English",
 "Предпросмотр недоступен.": "Preview unavailable.",
 "Источник не ответил вовремя. Попробуйте повторить.": "The source did not respond in time. Try again.",
 "Источник не вернул данные о видео.": "The source did not return video details.",
 "Проверьте доступность ссылки и повторите.": "Check the link and try again.",
 "Не удалось скачать. Проверьте доступность ссылки и повторите.": "Could not download. Check the link and try again.",
 "Некорректная ссылка": "Invalid link",
 "Введите полную ссылку https://…": "Enter a complete https:// link.",
 "Добавьте ссылку на отдельное видео, а не плейлист.": "Add an individual video link, not a playlist.",
 "Остановлено.": "Stopped.",
 "Нужен вход в аккаунт.": "Sign-in required.",
 "Возникла ошибка. Повторите попытку.": "Something went wrong. Try again.",
 "Источник требует подтверждения сессии или входа. Для YouTube можно выбрать cookies.txt в настройках и повторить загрузку.": "The source requires a confirmed session or sign-in. For YouTube, check the sign-in options in Settings.",
 "Источник временно ограничил запросы. Подождите несколько минут и повторите загрузку.": "The source is rate limiting requests. Wait a few minutes and try again.",
 "Источник отклонил доступ к видео (HTTP 403 / проверка браузера). Для YouTube попробуйте cookies.txt в настройках; также проверьте доступ через вашу сеть.": "The source refused access (HTTP 403). Check whether the video is available on your network.",
 "Не удалось обработать JavaScript-проверку источника. Проверьте комплект движков рядом с приложением.": "Could not complete the source's JavaScript check. Verify the download engines included with Flow.",
 "Видео недоступно или удалено. Проверьте ссылку.": "The video is unavailable or has been removed. Check the link.",
 "Выбранный формат недоступен. Попробуйте исходный контейнер или другое качество.": "The selected format is unavailable. Try Original or a different quality.",
 "Недостаточно места на диске. Освободите место и повторите.": "Not enough disk space. Free up space and try again.",
 "Папка недоступна.": "The folder is unavailable.",
 "Файл перемещён или удалён.": "The file has been moved or deleted.",
 "Нужна публичная HTTP/HTTPS-ссылка без пароля.": "Enter a public HTTP or HTTPS link without a password.",
 "Локальные адреса не поддерживаются.": "Local addresses are not supported.",
 "Локальные и служебные адреса не поддерживаются.": "Local and reserved addresses are not supported.",
 "Такая загрузка уже есть в очереди.": "This download is already queued.",
 "Действие недоступно для текущего состояния.": "This action is unavailable in the current state.",
 "Выберите существующую папку.": "Choose an existing folder.",
 "Добавляйте не более 100 ссылок за раз.": "Add no more than 100 links at a time.",
 "Б": "B",
 "КБ": "KB",
 "МБ": "MB",
 "ГБ": "GB",
 "МБ/с": "MB/s"
};
const russianRegions=new Set(['AM','AZ','BY','KZ','KG','MD','RU','TJ','TM','UA','UZ']);
export function detectLanguage(locale:string):Language{
 const parts=locale.split(/[-_]/);
 const region=parts.slice(1).find(p=>/^[a-z]{2}$/i.test(p))?.toUpperCase();
 if(region==='CN')return 'zh-CN';
 if(region)return russianRegions.has(region)?'ru':'en';
 return ['ru','be','uk','kk'].includes(parts[0].toLowerCase())?'ru':'en';
}
const isLanguage=(value:unknown):value is Language=>value==='ru'||value==='en'||value==='zh-CN';
let systemLanguage=detectLanguage(navigator.language);
let languageSetting:LanguageSetting='system';
export let language:Language=systemLanguage;
export function getLanguageSetting():LanguageSetting{return languageSetting;}
export function setLanguageSetting(value:LanguageSetting,save=true){
 languageSetting=value;
 language=value==='system'?systemLanguage:value;
 document.documentElement.lang=language;
 if(save){try{localStorage.setItem('flow-language',value);}catch{/* Restricted storage. */}}
}
export function initLanguage(system?:unknown){
 if(isLanguage(system))systemLanguage=system;
 let saved:unknown;
 try{saved=localStorage.getItem('flow-language');}catch{/* Restricted storage. */}
 setLanguageSetting(isLanguage(saved)?saved:'system',false);
}
export const t=(ru:string):string=>language==='ru'?ru:language==='zh-CN'?(chinese[ru]??english[ru]??ru):(english[ru]??ru);
export const variant=(ru:string,en:string):string=>language==='ru'?ru:language==='zh-CN'?(chinese[ru]??en):en;
export function localizedError(value:unknown){
 const raw=String(value??'');
 if(language==='ru'||!/[А-Яа-яЁё]/.test(raw))return raw;
 return (language==='zh-CN'?chinese[raw]:english[raw])??t('Возникла ошибка. Повторите попытку.');
}
