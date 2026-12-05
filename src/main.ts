import {getLanguageSetting,initLanguage,language,localizedError,setLanguageSetting,t as tr,variant,type LanguageSetting} from './language';
import './styles.css';
import {bytes,mountMaintenance} from './maintenance';
import brandMark from './assets/flow-mark.svg?raw';
import {createIcons,ArrowDownToLine,Video,History,Settings2,FolderOpen,Plus,Pause,Play,X,RotateCcw,Search,Check,Link,LoaderCircle,Trash2} from 'lucide';
import {call,onEngineSetup,onState} from './api';
import type {Snapshot,Task,MediaMetadata,BatchResult,Settings} from './types';

const icons={ArrowDownToLine,Video,History,Settings2,FolderOpen,Plus,Pause,Play,X,RotateCcw,Search,Check,Link,LoaderCircle,Trash2};
const icon=(name:string,cls='')=>`<i data-lucide="${name}" class="${cls}" aria-hidden="true"></i>`;
const esc=(v:unknown)=>String(v??'').replace(/[&<>"']/g,c=>({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]!));
const $=<T extends HTMLElement>(selector:string)=>document.querySelector<T>(selector)!;
let state:Snapshot;let page='downloads';let filter='all';let search='';let ready=false;let externalEngines=false;let importingEngines=false;let setupStage='';let previewVersion=0;let previewTimer:ReturnType<typeof setTimeout>;let toastTimer:ReturnType<typeof setTimeout>;
let adding=false;
let batchFeedback:{input:string;html:string}|null=null;
const pendingTasks=new Set<string>();
let composerDraft={input:'',format:'video',quality:'1080'};
let defaultSave=Promise.resolve();
const covers=new Map<string,string>();const coverPending=new Set<string>();const coverUnavailable=new Set<string>();const previewPending=new Set<string>();
const active=(t:Task)=>['preparing','downloading','processing'].includes(t.state);
const labels:Record<string,string>={queued:'В очереди',preparing:'Подготовка',downloading:'Загрузка',processing:'Обработка',paused:'Приостановлено',cancelled:'Отменено',completed:'Готово',failed:'Ошибка'};
const drawIcons=()=>createIcons({icons,attrs:{'stroke-width':1.7}});
const time=(s:number|null)=>s===null?'':`${Math.floor(s/60)}:${Math.floor(s%60).toString().padStart(2,'0')}`;
function toast(message:unknown,error=false){const el=$('#toast');el.textContent=error?localizedError(message):String(message);el.className=`toast visible ${error?'error':''}`;clearTimeout(toastTimer);toastTimer=setTimeout(()=>el.className='toast',6500);}
async function act<T>(name:string,args?:Record<string,unknown>):Promise<T|undefined>{try{return await call<T>(name,args);}catch(e){toast(e,true);return undefined;}}
function acceptState(next:Snapshot){
 if(state && next.revision<state.revision)return;
 const previous=new Map(state?.tasks.map(t=>[t.id,t.state]));
 const changed=next.tasks.filter(t=>previous.has(t.id)&&previous.get(t.id)!==t.state);
 state=next;
 const announcement=document.querySelector('#task-announcement');
 if(announcement&&changed.length)announcement.textContent=changed.slice(0,3).map(t=>`${t.title}: ${tr(labels[t.state])}`).join('. ');
}
async function syncState(){
 const next=await act<Snapshot>('get_state');
 if(next){acceptState(next);refresh();}
}
function updateQuality(){
 const audio=['audio','mp3','m4a'].includes($<HTMLSelectElement>('#format').value);
 const quality=$<HTMLSelectElement>('#quality');
 quality.disabled=audio;
 quality.parentElement!.hidden=audio;
}
function saveOptions(){
 const options={format:$<HTMLSelectElement>('#format').value,quality:Number($<HTMLSelectElement>('#quality').value)};
 composerDraft={input:$<HTMLTextAreaElement>('#urls').value,format:options.format,quality:String(options.quality)};
 defaultSave=defaultSave.then(async()=>{await act('set_default_options',{options});await syncState();});
}
function qualityOptions(selected:string){
 const values=[...new Set([0,480,720,1080,1440,2160,4320,Number(selected)])].sort((a,b)=>b-a);
 return values.map(value=>`<option value="${value}" ${String(value)===selected?'selected':''}>${value?`${variant('До','Up to')} ${value}p`:tr('Лучшее качество')}</option>`).join('');
}
function wireFormats(){
 const list=document.querySelector('#available-formats');
 if(!list)return;
 list.querySelectorAll<HTMLButtonElement>('[data-height]').forEach(button=>button.onclick=()=>{
  const height=button.dataset.height!;
  const quality=$<HTMLSelectElement>('#quality');
  quality.innerHTML=qualityOptions(height);
  const format=$<HTMLSelectElement>('#format');
  format.value=button.dataset.ext==='mp4'?'mp4':'video';
  updateQuality();saveOptions();
  list.querySelectorAll('button').forEach(b=>b.setAttribute('aria-pressed',String(b===button)));
 });
}
function formatList(metadata:MediaMetadata){
 if(!metadata.formats?.length)return `<p class="hint format-note">${tr('Источник не сообщил доступные варианты.')}</p>`;
 return `<details class="format-details"><summary>${variant('Доступные варианты','Available formats')} · ${metadata.formats.length}</summary><p class="hint">${tr('Выбор задаёт предел качества и режим MP4 либо исходный формат. Размер видеопотока не включает отдельную звуковую дорожку.')}</p><div id="available-formats" class="format-list">${metadata.formats.map(f=>`<button type="button" class="format-choice" data-height="${f.height}" data-ext="${esc(f.ext)}" aria-pressed="false"><strong>${f.height}p · ${esc(f.ext.toUpperCase())}</strong><span>${f.size_bytes===null?tr('Размер неизвестен'):`${f.approximate?'≈ ':''}${bytes(f.size_bytes)}`}${f.video_only?tr(' · без звука'):''}</span></button>`).join('')}</div></details>`;
}
function theme(){const settings=state.settings;const dark=settings.theme==='dark'||settings.theme==='system'&&matchMedia('(prefers-color-scheme: dark)').matches;document.documentElement.dataset.theme=dark?'dark':'light';}
function image(m:MediaMetadata,cls=''){const data=m.cover_id&&covers.get(m.cover_id);return `<div class="cover ${cls}" ${m.cover_id?`data-cover="${esc(m.cover_id)}"`:''}>${data?`<img src="${data}" alt="" loading="lazy">`:icon('video')}${m.duration?`<span class="duration">${time(m.duration)}</span>`:''}</div>`;}
async function loadCovers(){const ids=[...document.querySelectorAll<HTMLElement>('[data-cover]')].map(el=>el.dataset.cover!).filter(id=>!covers.has(id)&&!coverPending.has(id)&&!coverUnavailable.has(id));await Promise.all(ids.map(async id=>{coverPending.add(id);try{const data=await call<string>('get_cover',{id});covers.set(id,data);if(covers.size>120)covers.delete(covers.keys().next().value!);document.querySelectorAll(`[data-cover="${id}"]`).forEach(el=>{const duration=el.querySelector('.duration');el.innerHTML=`<img src="${data}" alt="" loading="lazy">`;if(duration)el.append(duration);});}catch{coverUnavailable.add(id);if(coverUnavailable.size>256)coverUnavailable.delete(coverUnavailable.values().next().value!);}finally{coverPending.delete(id);}}));}
function shell(){
 $('#app').innerHTML=`<div class="app-shell"><aside class="sidebar"><a class="brand" href="#" aria-label="Flow"><span class="brand-mark">${brandMark}</span><span>Flow</span></a><nav aria-label="${tr('Основная навигация')}"><button data-page="downloads" class="nav active">${icon('arrow-down-to-line')}<span>${tr('Загрузки')}</span><span id="nav-count" class="nav-count">0</span></button><button data-page="history" class="nav">${icon('history')}<span>${tr('История')}</span></button></nav><div class="sidebar-bottom"><button data-page="settings" class="nav">${icon('settings-2')}<span>${tr('Настройки')}</span></button></div></aside><main><header class="topbar"><div><h1 id="page-title">${tr('Загрузки')}</h1></div><button class="button subtle" id="open-folder">${icon('folder-open')}<span>${tr('Папка загрузок')}</span></button></header><div id="notice" role="status"></div><div id="content"></div></main></div><div id="task-announcement" class="sr-only" role="status" aria-live="polite"></div><div id="toast" class="toast" role="status" aria-live="polite"></div>`;
 document.querySelectorAll<HTMLButtonElement>('[data-page]').forEach(b=>b.onclick=()=>{page=b.dataset.page!;filter='all';search='';renderPage();});
 $('.brand').onclick=e=>{e.preventDefault();page='downloads';filter='all';search='';renderPage();};
 $('#open-folder').onclick=()=>void act('open_download_folder');
 renderPage();
}
function renderPage(){
 const previous=document.querySelector<HTMLTextAreaElement>('#urls');
 if(previous)composerDraft={input:previous.value,format:$<HTMLSelectElement>('#format').value,quality:$<HTMLSelectElement>('#quality').value};
 previewVersion++;
 clearTimeout(previewTimer);
 $('main').scrollTop=0;
 document.querySelectorAll<HTMLElement>('[data-page]').forEach(b=>{const selected=b.dataset.page===page;b.classList.toggle('active',selected);if(selected)b.setAttribute('aria-current','page');else b.removeAttribute('aria-current');});
 $('#page-title').textContent=page==='downloads'?tr('Загрузки'):page==='history'?tr('История'):tr('Настройки');

 if(page==='settings'){renderSettings();refresh();return;}
 $('#content').innerHTML=`${page==='downloads'?`<section class="composer glass" aria-label="${tr('Добавить загрузку')}"><div class="composer-heading"><h2>${tr('Новая загрузка')}</h2><kbd title="${tr('Добавить ссылки')}">Ctrl + Enter</kbd></div><div class="url-wrap">${icon('link')}<textarea id="urls" rows="2" placeholder="${tr('Ссылка на видео или аудио')}" aria-label="${tr('Ссылки на видео')}" spellcheck="false"></textarea><button class="icon-button" id="preview-button" aria-label="${tr('Получить предпросмотр')}" title="${tr('Предпросмотр первой ссылки')}">${icon('search')}</button></div><div class="composer-controls"><div class="options"><label><span class="sr-only">${tr('Формат')}</span><select id="format" aria-label="${tr('Формат')}"><option value="video">${tr('Видео · исходный')}</option><option value="mp4">${tr('Видео · MP4')}</option><option value="audio">${tr('Аудио · исходное')}</option><option value="mp3">${tr('Аудио · MP3')}</option><option value="m4a">${tr('Аудио · M4A')}</option></select></label><label><span class="sr-only">${tr('Качество')}</span><select id="quality" aria-label="${tr('Качество')}"><option value="0">${tr('Лучшее качество')}</option><option value="2160">${variant('До','Up to')} 4K</option><option value="1080" selected>${variant('До','Up to')} 1080p</option><option value="720">${variant('До','Up to')} 720p</option><option value="480">${variant('До','Up to')} 480p</option></select></label></div><button id="add" class="button primary">${icon('plus')}${tr('Добавить')}</button></div><div id="preview" aria-live="polite"></div><div id="batch-errors" role="alert"></div></section>`:''}<section class="queue-section"><div class="section-heading"><div class="section-title"><h2 id="queue-heading" tabindex="-1">${page==='downloads'?tr('Очередь'):tr('Сохранённое')}</h2><span id="queue-count" class="count"></span></div><button id="queue-toggle" class="button subtle">${icon('pause')}${tr('Приостановить очередь')}</button>${page==='history'?`<button id="clear-history" class="button subtle">${icon('trash-2')}${tr('Очистить готовые')}</button>`:''}</div><div class="list-toolbar"><div class="tabs" role="group" aria-label="${tr('Фильтр загрузок')}"><button data-filter="all" class="selected" aria-pressed="true">${tr('Все')}</button><button data-filter="active" aria-pressed="false">${tr('В работе')}</button><button data-filter="completed" aria-pressed="false">${tr('Готовые')}</button><button data-filter="failed" aria-pressed="false">${tr('Ошибки')}</button></div><label class="search">${icon('search')}<input id="search" placeholder="${tr('Найти загрузку')}" aria-label="${tr('Поиск по названию или источнику')}"></label></div><div id="task-list"></div></section>`;
 if(page==='downloads'){
  $<HTMLTextAreaElement>('#urls').value=composerDraft.input;
  if(batchFeedback?.input===composerDraft.input)$('#batch-errors').innerHTML=batchFeedback.html;
  $<HTMLSelectElement>('#format').value=composerDraft.format;
  $<HTMLSelectElement>('#quality').innerHTML=qualityOptions(composerDraft.quality);
  $<HTMLButtonElement>('#add').disabled=adding;
  updateQuality();
  $('#add').onclick=()=>void add();$('#preview-button').onclick=()=>void preview();
  $('#urls').oninput=()=>{batchFeedback=null;$('#batch-errors').innerHTML='';previewVersion++;clearTimeout(previewTimer);$('#preview').innerHTML='';const input=$<HTMLTextAreaElement>('#urls').value.trim();if(input&&!input.includes('\n'))previewTimer=setTimeout(()=>void preview(),900);};
  $('#format').onchange=()=>{updateQuality();saveOptions();};
  $('#quality').onchange=saveOptions;
 }
 $('#search').oninput=()=>{search=$<HTMLInputElement>('#search').value;renderTasks();};
 document.querySelectorAll<HTMLButtonElement>('[data-filter]').forEach(b=>b.onclick=()=>{filter=b.dataset.filter!;document.querySelectorAll('[data-filter]').forEach(el=>{const selected=(el as HTMLElement).dataset.filter===filter;el.classList.toggle('selected',selected);el.setAttribute('aria-pressed',String(selected));});renderTasks();});
 $('#queue-toggle').onclick=()=>void act('set_queue_paused',{paused:!state.queue_paused});
 if(page==='history')$('#clear-history').onclick=()=>void act('clear_history');
 refresh();
}
async function add(){
 if(adding||page!=='downloads')return;
 const field=$<HTMLTextAreaElement>('#urls');
 const submitted=field.value;
 if(!submitted.trim()){field.focus();return;}
 const options={quality:Number($<HTMLSelectElement>('#quality').value),format:$<HTMLSelectElement>('#format').value};
 adding=true;
 $<HTMLButtonElement>('#add').disabled=true;
 try{
  const result=await act<BatchResult>('add_tasks',{input:submitted.trim(),options});
  if(!result)return;
  const feedback=result.errors.map(e=>`<p>${variant('Строка','Line')} ${e.line}: ${esc(localizedError(e.message))}</p>`).join('');
  batchFeedback=result.errors.length?{input:submitted,html:feedback}:null;
  const current=document.querySelector<HTMLTextAreaElement>('#urls');
  if(current?.value===submitted){
   $('#batch-errors').innerHTML=feedback;
   if(!result.errors.length){
    current.value='';$('#preview').innerHTML='';previewVersion++;clearTimeout(previewTimer);
   }
  }
  if(!result.errors.length&&composerDraft.input===submitted)composerDraft.input='';
  if(result.added.length)toast(state.queue_paused?tr('Добавлено в приостановленную очередь. Нажмите «Продолжить очередь».'):`${variant('Добавлено','Added')}: ${result.added.length}`);
  await syncState();
 }finally{
  adding=false;
  const button=document.querySelector<HTMLButtonElement>('#add');
  if(button)button.disabled=false;
 }
}
async function preview(){const url=$<HTMLTextAreaElement>('#urls')?.value.split('\n').find(l=>l.trim())?.trim();clearTimeout(previewTimer);if(!url||previewPending.has(url))return;previewPending.add(url);const version=++previewVersion;$('#preview').innerHTML=`<div class="preview-loading">${icon('loader-circle','spin')}${tr('Получаем название и обложку…')}</div>`;drawIcons();
 try{const m=await call<MediaMetadata>('preview',{url});if(version!==previewVersion||page!=='downloads')return;$('#preview').innerHTML=`<div class="preview-card">${image(m)}<div><span class="source">${esc(m.source)}</span><strong title="${esc(m.title)}">${esc(m.title)}</strong><span class="hint">${m.duration?time(m.duration):''}</span></div><span class="preview-check">${icon('check')}</span></div>${formatList(m)}`;wireFormats();drawIcons();void loadCovers();}catch(e){if(version===previewVersion&&page==='downloads')$('#preview').innerHTML=`<p class="preview-error">${esc(localizedError(e))} ${tr('Ссылку всё равно можно добавить.')}</p>`;}finally{previewPending.delete(url);}}
async function importEngines(online=false){
 if(importingEngines)return;
 importingEngines=true;setupStage=online?'start':'';refresh();
 try{if(await call<boolean>(online?'install_online_engines':'import_external_engines')){ready=await call<boolean>('engine_ready');toast(tr('Компоненты подключены.'));}}
 catch(e){toast(e,true);}
 finally{importingEngines=false;setupStage='';refresh();}
}
function refresh(){theme();$('#nav-count').textContent=String(state.tasks.filter(t=>!['completed','cancelled','failed'].includes(t.state)).length);
 $('#notice').innerHTML=state.notice?`<div class="notice">${esc(localizedError(state.notice))}</div>`:!ready&&!externalEngines?`<div class="notice">${tr('Не найден комплект движков. Восстановите папку resources рядом с приложением.')}</div>`:'';
 if(externalEngines&&!ready){
  $('#notice').insertAdjacentHTML('beforeend',`<div class="notice"><p>${tr('Flow скачает проверенные компоненты с официальных страниц (около 101 МБ). Это нужно только один раз.')}</p><button class="button primary" id="install-engines" ${importingEngines?'disabled':''}>${tr('Скачать и установить компоненты')}</button> <button class="button" id="import-engines" ${importingEngines?'disabled':''}>${tr('Подключить компоненты')}</button>${setupStage?`<p role="status">${setupStage==='verify'?tr('Проверяю и подключаю компоненты…'):tr('Скачиваю компоненты…')+(setupStage==='start'?'':' '+esc(setupStage))}</p>`:''}</div>`);
  $('#install-engines').onclick=()=>void importEngines(true);
  $('#import-engines').onclick=()=>void importEngines();
 }
 if(page!=='settings'){const b=$('#queue-toggle');b.innerHTML=icon(state.queue_paused?'play':'pause')+(state.queue_paused?tr('Продолжить очередь'):tr('Приостановить очередь'));renderTasks();}drawIcons();}
function renderTasks(){
 const focused=document.activeElement as HTMLElement|null;const focusedId=focused?.dataset.id;const focusedAction=focused?.dataset.action;const focusedRow=focused?.closest('.task-row');const rowIndex=focusedRow?[...document.querySelectorAll('.task-row')].indexOf(focusedRow):-1;
 const tasks=state.tasks.filter(t=>(page!=='history'||['completed','failed','cancelled'].includes(t.state))&&(filter==='all'||filter==='active'&&['queued','preparing','downloading','processing','paused'].includes(t.state)||t.state===filter)&&`${t.title} ${t.source}`.toLowerCase().includes(search.toLowerCase())).slice().reverse();
 $('#queue-count').textContent=String(tasks.length);
 $('#task-list').innerHTML=tasks.length?tasks.map(taskRow).join(''):`<div class="empty"><h3>${search||filter!=='all'?tr('Ничего не найдено'):page==='history'?tr('История пуста'):tr('Нет загрузок')}</h3><p>${search||filter!=='all'?tr('Попробуйте другой запрос или фильтр.'):page==='history'?tr('Завершённые загрузки появятся здесь.'):tr('Добавьте ссылку, чтобы начать загрузку.')}</p></div>`;
 document.querySelectorAll<HTMLButtonElement>('[data-action]').forEach(button=>button.onclick=async()=>{
  const id=button.dataset.id!;
  if(pendingTasks.has(id))return;
  pendingTasks.add(id);
  renderTasks();
  try{
   const action=button.dataset.action!;
   if(action==='open'||action==='reveal')await act('open_task_file',{id,reveal:action==='reveal'});
   else await act('task_action',{id,action});
   await syncState();
  }finally{
   pendingTasks.delete(id);
   refresh();
  }
 });
 if(focusedId&&focusedAction){
  const selector=`[data-id="${CSS.escape(focusedId)}"]`;
  const target=document.querySelector<HTMLButtonElement>(`${selector}[data-action="${CSS.escape(focusedAction)}"]`)
   ??document.querySelector<HTMLButtonElement>(selector)
   ??document.querySelectorAll('.task-row')[Math.max(0,Math.min(rowIndex,tasks.length-1))]?.querySelector<HTMLButtonElement>('button')
   ??document.querySelector<HTMLElement>('#queue-heading');
  target?.focus({preventScroll:true});
 }
 drawIcons();void loadCovers();}
function taskRow(t:Task){
 const action=(name:string,label:string,i:string)=>`<button class="icon-button" data-action="${name}" aria-disabled="${pendingTasks.has(t.id)}" data-id="${esc(t.id)}" aria-label="${label}: ${esc(t.title)}" title="${label}">${icon(i)}</button>`;
 let actions='';if(['queued','preparing','downloading'].includes(t.state))actions+=action('pause',tr('Приостановить'),'pause');if(t.state==='paused')actions+=action('resume',tr('Продолжить'),'play');if(active(t)||['queued','paused'].includes(t.state))actions+=action('cancel',tr('Отменить'),'x');if(['failed','cancelled'].includes(t.state))actions+=action('retry',tr('Повторить'),'rotate-ccw');if(t.state==='completed')actions+=action('open',tr('Открыть файл'),'play')+action('reveal',tr('Показать в папке'),'folder-open')+action('redownload',tr('Скачать заново'),'rotate-ccw');if(!active(t)&&t.state!=='queued')actions+=action('remove',tr('Удалить запись'),'x');
 const progress=t.progress===null?'':`${Math.round(t.progress)}%`;const detail=t.state==='downloading'?[progress,t.speed?`${(t.speed/1024/1024).toFixed(1)} ${tr('МБ/с')}`:'',t.eta!==null?`${variant('Осталось','Remaining')} ${time(t.eta)}`:''].filter(Boolean).join(' · '):t.state==='completed'?new Date(t.created*1000).toLocaleDateString(language==='ru'?'ru-RU':language==='zh-CN'?'zh-CN':'en-GB'):'';
 const actual=t.file_info;
 const actualLabel=actual?[actual.height?`${actual.height}p`:null,t.final_path?.split('.').pop()?.toUpperCase()??actual.container,bytes(actual.size_bytes)].filter(Boolean).join(' · '):null;
 return `<article class="task-row ${t.state}">${image(t)}<div class="task-body"><div class="task-title-row"><h3 title="${esc(t.title)}">${esc(t.title)}</h3><span class="task-status">${t.state==='completed'?icon('check'):''}${tr(labels[t.state])}</span></div><div class="task-meta"><span>${esc(t.source)}</span><span>·</span><span>${actualLabel?esc(actualLabel):(['audio','mp3','m4a'].includes(t.options.format)?t.options.format==='audio'?tr('Аудио'):t.options.format.toUpperCase():t.options.quality?`${variant('До','Up to')} ${t.options.quality}p`:tr('Лучшее'))+(t.options.format==='mp4'?' · MP4':'')}</span><span class="task-detail">${detail}</span></div>${active(t)?`<div role="progressbar" aria-label="${esc(t.title)}: ${tr(labels[t.state])}" aria-valuemin="0" aria-valuemax="100" ${t.progress!==null&&t.state!=='processing'?`aria-valuenow="${Math.round(t.progress)}"`:''} class="progress-track ${t.progress===null||t.state==='processing'?'indeterminate':''}"><div style="width:${t.progress??30}%"></div></div>`:''}${t.error?`<p class="task-error">${esc(localizedError(t.error))}</p>`:''}</div><div class="task-actions">${actions}</div></article>`;
}
function renderSettings(){const s=state.settings;$('#content').innerHTML=`<section class="settings-panel"><h2>${tr('Загрузки')}</h2><div class="setting-row"><div><label for="folder">${tr('Папка сохранения')}</label><p>${tr('Новые задачи используют эту папку.')}</p><span class="folder-path" id="folder">${esc(s.folder)}</span></div><button id="choose" class="button">${icon('folder-open')}${tr('Выбрать')}</button></div><div class="setting-row"><div><label for="parallel">${tr('Одновременные загрузки')}</label><p>${tr('Сколько видео скачивать одновременно.')}</p></div><span class="settings-select"><select id="parallel">${[1,2,3].map(n=>`<option ${n===s.parallel?'selected':''}>${n}</option>`).join('')}</select></span></div><div class="setting-row"><div><label for="rate">${tr('Скорость одной загрузки')}</label><p>${tr('КиБ/с. Ноль — без ограничения.')}</p></div><input id="rate" type="number" min="0" max="1000000" value="${s.rate_kib}"></div><div class="setting-row"><div><label for="naming">${tr('Имена файлов')}</label><p>${tr('ID источника защищает от совпадений названий.')}</p></div><span class="settings-select"><select id="naming"><option value="source" ${s.naming==='source'?'selected':''}>${tr('Название + ID')}</option><option value="date" ${s.naming==='date'?'selected':''}>${tr('Дата + название + ID')}</option></select></span></div><h2>${tr('Доступ к YouTube')}</h2><div class="setting-row"><div><label>${tr('Cookies YouTube')}</label><p>${tr('Необязательно. Файл cookies.txt из вашей сессии YouTube.')}</p><span class="folder-path" id="youtube-cookie-path" data-path="${esc(s.youtube_cookie_file??'')}">${esc(s.youtube_cookie_file??tr('Не выбран'))}</span></div><div class="setting-buttons"><button id="choose-cookies" class="button">${tr('Выбрать файл')}</button><button id="clear-cookies" class="icon-button" aria-label="${tr('Отключить cookies YouTube')}">${icon('x')}</button></div></div><h2>${tr('Внешний вид')}</h2><div class="setting-row"><label for="language">${tr('Язык интерфейса')}</label><span class="settings-select"><select id="language">${[['system',tr('Как в системе')],['ru','Русский'],['en','English'],['zh-CN','简体中文']].map(([value,label])=>`<option value="${value}" ${getLanguageSetting()===value?'selected':''}>${label}</option>`).join('')}</select></span></div><div class="setting-row"><div><label for="theme">${tr('Оформление')}</label></div><span class="settings-select"><select id="theme">${[['system',tr('Как в системе')],['light',tr('Светлое')],['dark',tr('Тёмное')]].map(([v,l])=>`<option value="${v}" ${s.theme===v?'selected':''}>${l}</option>`).join('')}</select></span></div><div class="settings-actions"><span>${tr('Параметры загрузки применяются к новым задачам.')}</span><button class="button primary" id="save-settings">${icon('check')}${tr('Сохранить')}</button></div><div id="maintenance"></div></section>`;
 mountMaintenance($('#maintenance'));
 $('#choose-cookies').onclick=async()=>{const target=$('#youtube-cookie-path');const path=await act<string|null>('choose_youtube_cookies');if(path&&target.isConnected){target.dataset.path=path;target.textContent=path;}};
 $('#clear-cookies').onclick=()=>{$('#youtube-cookie-path').dataset.path='';$('#youtube-cookie-path').textContent=tr('Не выбран');};
 $('#choose').onclick=async()=>{const target=$('#folder');const path=await act<string|null>('choose_folder');if(path&&target.isConnected)target.textContent=path;};
 $('#save-settings').onclick=async()=>{const settings:Settings={default_options:state.settings.default_options,youtube_cookie_file:$('#youtube-cookie-path').dataset.path||null,folder:$('#folder').textContent!,parallel:Number($<HTMLSelectElement>('#parallel').value),rate_kib:Number($<HTMLInputElement>('#rate').value),naming:$<HTMLSelectElement>('#naming').value,theme:$<HTMLSelectElement>('#theme').value};const selectedLanguage=$<HTMLSelectElement>('#language').value as LanguageSetting;try{await call('update_settings',{settings});await syncState();if(selectedLanguage!==getLanguageSetting()){setLanguageSetting(selectedLanguage);await call('set_dialog_language',{language}).catch(()=>undefined);batchFeedback=null;shell();$('#language')?.focus();}toast(tr('Настройки сохранены'));}catch(e){toast(e,true);}};drawIcons();}
document.addEventListener('keydown',e=>{if(e.ctrlKey&&e.key==='Enter'&&page==='downloads'){e.preventDefault();void add();}});
matchMedia('(prefers-color-scheme: dark)').addEventListener('change',()=>{if(state)theme();});
async function boot(){const system=await call<string>('system_language').catch(()=>undefined);initLanguage(system);await call('set_dialog_language',{language}).catch(()=>undefined);try{state=await call<Snapshot>('get_state');ready=await call<boolean>('engine_ready');externalEngines=await call<boolean>('external_engines_required').catch(()=>false);const defaults=state.settings.default_options??{format:'video',quality:1080};composerDraft.format=defaults.format;composerDraft.quality=String(defaults.quality);shell();if(externalEngines)await onEngineSetup(stage=>{if(importingEngines&&['yt-dlp','Deno','FFmpeg','verify'].includes(stage)){setupStage=stage;refresh();}}).catch(()=>undefined);await onState(next=>{acceptState(next);refresh();});await syncState();}catch(e){$('#app').innerHTML=`<div class="startup-error"><h1>Flow</h1><p>${tr('Откройте приложение через Flow.')}</p><p>${esc(localizedError(e))}</p></div>`;}}
void boot();
