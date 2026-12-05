import {test,expect} from '@playwright/test';
test.beforeEach(async({page})=>{
 await page.addInitScript(()=>{
  const w=window as any;let counter=0;const callbacks=new Map();const listeners=new Map();
  const state={revision:0,queue_paused:false,notice:null,settings:{folder:'C:\\TestData\\Videos',parallel:2,rate_kib:0,naming:'source',theme:'light'},tasks:[] as any[]};
  (state.settings as any).default_options=JSON.parse(localStorage.getItem('test-options')||'{"format":"mp4","quality":720}');
  w.testState=state;w.calls=[];w.triggerClose=()=>{const id=listeners.get('close-requested');if(id)callbacks.get(id)({payload:null});};
  const notify=()=>{state.revision++;const id=listeners.get('state-changed');if(id)callbacks.get(id)({payload:structuredClone(state)});};w.notify=notify;
  w.__TAURI_INTERNALS__={transformCallback:(fn:any)=>{callbacks.set(++counter,fn);return counter;},invoke:async(cmd:string,args:any)=>{
   w.calls.push({cmd,args});
   if(cmd==='plugin:event|listen'){listeners.set(args.event,args.handler);return args.handler;}
   if(cmd==='system_language')return sessionStorage.getItem('test-system-language')??'ru';
   if(cmd==='get_state')return structuredClone(state);
   if(cmd==='external_engines_required')return sessionStorage.getItem('external-engines')==='required';
   if(cmd==='engine_ready')return sessionStorage.getItem('external-engines')!=='required'||w.engineImported===true;
   if(cmd==='import_external_engines'){w.engineImported=w.allowEngineImport===true;return w.engineImported;}
   if(cmd==='install_online_engines'){if(!w.onlineSetupOK)throw 'Offline';w.engineImported=true;return true;}
   if(cmd==='set_default_options'){(state.settings as any).default_options=args.options;localStorage.setItem('test-options',JSON.stringify(args.options));notify();return;}
   if(cmd==='engine_updates_enabled')return !w.disableEngineUpdates;
   if(cmd==='engine_update')return {current:args.action==='install'?'2026.11.26':'2026.11.17',latest:args.action==='status'?null:'2026.11.26',can_rollback:args.action==='install',update_available:args.action==='check'};
   if(cmd==='storage_info')return {temporary_bytes:4000,cover_bytes:1000,reclaimable_bytes:args.clean?0:3000,removed_bytes:args.clean?3000:0};
   if(cmd==='preview'){await new Promise(r=>setTimeout(r,args.url.includes('slow')?1500:30));return {title:args.url.includes('slow')?'Старое название':w.previewTitle??'<img src=x onerror=alert(1)> Название видео',source:'example.com',duration:185,formats:[{height:720,ext:'mp4',size_bytes:5000000,approximate:false,video_only:false},{height:1440,ext:'webm',size_bytes:12000000,approximate:true,video_only:true}],cover_id:'a'.repeat(64)};}
   if(cmd==='get_cover')throw 'нет обложки';
   if(cmd==='add_tasks'){state.tasks.push({id:'task1',title:'Тестовая загрузка',source:'example.com',options:args.options,state:'queued',created:1000,progress:null,speed:null,eta:null,error:null,cover_id:null,duration:null});notify();return {added:['task1'],errors:args.input.includes('bad')?[{line:2,message:'Некорректная ссылка'}]:[]};}
   if(cmd==='task_action'){state.tasks[0].state=args.action==='pause'?'paused':'queued';notify();return;}
   if(cmd==='set_queue_paused'){state.queue_paused=args.paused;notify();return;}
   if(cmd==='update_settings'){state.settings=args.settings;notify();return;}
   if(cmd==='choose_folder')return 'C:\\Видео';
   if(cmd==='choose_youtube_cookies')return 'C:\\Video-test\\youtube-cookies.txt';
   return null;
  }};w.__TAURI_EVENT_PLUGIN_INTERNALS__={unregisterListener:()=>{}};
 });
 await page.goto('/');await expect(page.getByRole('heading',{name:'Загрузки',exact:true})).toBeVisible();
 await page.evaluate(()=>document.fonts.ready);
});
test('keyboard add, pause, batch errors and history actions',async({page})=>{
 await page.getByLabel('Ссылки на видео').fill('https://example.com/video\nbad');await page.keyboard.press('Control+Enter');
 await expect(page.getByText('Строка 2: Некорректная ссылка')).toBeVisible();await page.getByRole('button',{name:'Приостановить: Тестовая загрузка',exact:true}).click();await expect(page.getByText('Приостановлено',{exact:true})).toBeVisible();
 await page.evaluate(()=>{const w=window as any;w.testState.tasks[0].state='completed';w.notify();});
 await page.getByRole('button',{name:'История',exact:true}).click();await page.getByRole('button',{name:'Показать в папке: Тестовая загрузка'}).click();
 const calls=await page.evaluate(()=>(window as any).calls);expect(calls).toContainEqual({cmd:'open_task_file',args:{id:'task1',reveal:true}});
});
test('external components require explicit import and cancelling preserves the prompt',async({page})=>{
 await page.evaluate(()=>sessionStorage.setItem('external-engines','required'));
 await page.reload();
 const connect=page.getByRole('button',{name:'Подключить компоненты'});
 await expect(connect).toBeVisible();
 expect(await page.evaluate(()=>(window as any).calls.filter((c:any)=>c.cmd==='import_external_engines').length)).toBe(0);
 await connect.click();
 await expect(connect).toBeVisible();
 await page.evaluate(()=>(window as any).allowEngineImport=true);
 await connect.click();
 await expect(connect).toHaveCount(0);
 await expect(page.getByText('Компоненты подключены.')).toBeVisible();
});
test('online component setup needs a click, retries after failure and requires no folder selection',async({page})=>{
 await page.evaluate(()=>sessionStorage.setItem('external-engines','required'));
 await page.reload();
 const install=page.getByRole('button',{name:'Скачать и установить компоненты'});
 await expect(install).toBeVisible();
 const calls=()=>page.evaluate(()=>(window as any).calls.map((c:any)=>c.cmd));
 expect(await calls()).not.toContain('install_online_engines');
 await install.click();
 await expect(page.getByText('Offline',{exact:true})).toBeVisible();
 await expect(install).toBeEnabled();
 await page.evaluate(()=>(window as any).onlineSetupOK=true);
 await install.click();
 await expect(install).toHaveCount(0);
 await expect(page.getByText('Компоненты подключены.')).toBeVisible();
 expect((await calls()).filter((name:string)=>name==='install_online_engines')).toHaveLength(2);
 expect(await calls()).not.toContain('import_external_engines');
});
test('late preview ignored, title is text, missing cover placeholder',async({page})=>{
 await page.getByLabel('Ссылки на видео').fill('https://example.com/slow');await page.getByRole('button',{name:'Получить предпросмотр'}).click();
 await page.getByLabel('Ссылки на видео').fill('https://example.com/fast');await page.getByRole('button',{name:'Получить предпросмотр'}).click();
 await expect(page.locator('.preview-card strong')).toHaveText('<img src=x onerror=alert(1)> Название видео');
 await expect(page.locator('.preview-card img')).toHaveCount(0);await page.waitForTimeout(1700);await expect(page.locator('.preview-card strong')).not.toHaveText('Старое название');
});

test('compact preview wraps an unbroken title and keeps it available in full',async({page})=>{
 await page.setViewportSize({width:820,height:600});
 const title='ОченьДлинноеНазваниеБезПробелов'.repeat(8)+'"';
 await page.evaluate(value=>{(window as any).previewTitle=value;},title);
 await page.getByLabel('Ссылки на видео').fill('https://example.com/long-title');
 await page.getByRole('button',{name:'Получить предпросмотр'}).click();
 const previewTitle=page.locator('.preview-card strong');
 await expect(previewTitle).toHaveText(title);
 const lines=await previewTitle.evaluate(el=>Math.round(el.getBoundingClientRect().height/parseFloat(getComputedStyle(el).lineHeight)));
 expect(lines).toBe(2);
 await expect(previewTitle).toHaveAttribute('title',title);
});
test('light dark minimum layout and screenshots',async({page})=>{
 await page.screenshot({path:'docs/screenshots/light-empty.png'});
 await page.getByRole('button',{name:'Настройки',exact:true}).click();await page.getByLabel('Оформление').selectOption('dark');await page.getByRole('button',{name:'Сохранить',exact:true}).click();await expect(page.locator('html')).toHaveAttribute('data-theme','dark');
 await expect(page.locator('#toast')).not.toHaveClass(/visible/, {timeout:8000});
 await page.getByRole('button',{name:/Загрузки/}).click();await page.setViewportSize({width:820,height:600});
 expect(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth)).toBe(true);await page.screenshot({path:'docs/screenshots/dark-minimum.png'});
});

test('graphite redesign fills window, contains focus and handles all task states',async({page})=>{
 await page.evaluate(()=>{const w=window as any;w.testState.settings.theme='dark';w.notify();});
 await page.getByLabel('Ссылки на видео').focus();
 expect(await page.getByLabel('Ссылки на видео').evaluate(el=>({resize:getComputedStyle(el).resize,outline:getComputedStyle(el).outlineStyle}))).toEqual({resize:'none',outline:'none'});
 expect(await page.locator('.url-wrap').evaluate(el=>getComputedStyle(el).boxShadow)).not.toBe('none');
 expect(await page.locator('.app-shell').evaluate(el=>el.getBoundingClientRect().height)).toBe(760);
 await expect(page.getByText('Хорошее видео — под рукой.')).toHaveCount(0);
 await expect(page.getByText('Движки готовы')).toHaveCount(0);
 await page.screenshot({path:'docs/screenshots/dark-empty.png'});
 await page.evaluate(()=>{
  const w=window as any;
  const base={source:'example.com',options:{quality:1080,format:'mp4'},created:1731800000,progress:null,speed:null,eta:null,error:null,cover_id:null,duration:185};
  w.testState.tasks=[
   {...base,id:'done',title:'Завершённый ролик',state:'completed'},
   {...base,id:'error',title:'Видео с недоступным источником',state:'failed',error:'Источник временно недоступен. Повторите загрузку позже.'},
   {...base,id:'paused',title:'Длинное название видео — проверка отображения текста без наложения на кнопки и статус',state:'paused'},
   {...base,id:'loading',title:'Загрузка видео',state:'downloading',progress:64,speed:8200000,eta:32}
  ];w.notify();
 });
 await expect(page.getByRole('button',{name:'Открыть файл: Завершённый ролик'})).toBeVisible();
 await page.screenshot({path:'docs/screenshots/dark-queue.png'});
 await page.setViewportSize({width:820,height:600});
 await page.screenshot({path:'docs/screenshots/dark-queue-minimum.png'});
 expect(await page.evaluate(()=>document.documentElement.scrollWidth===innerWidth)).toBe(true);
 await page.getByRole('button',{name:'Настройки',exact:true}).click();
 await expect(page.getByLabel('Уменьшить прозрачность')).toHaveCount(0);
 await expect(page.getByLabel('Уменьшить движение')).toHaveCount(0);
 await expect(page.getByLabel('Оформление')).toBeVisible();
 await expect(page.getByLabel('Язык интерфейса')).toBeVisible();
 await page.getByRole('button',{name:'Сохранить',exact:true}).click();
 await expect(page.locator('#toast')).not.toHaveClass(/visible/, {timeout:8000});
 await expect(page.getByText('Rust + Tauri', {exact:false})).toHaveCount(0);
 expect(await page.locator('.sidebar').evaluate(el=>el.getBoundingClientRect().bottom)).toBe(600);
 await page.screenshot({path:'docs/screenshots/dark-settings-minimum.png'});
 await page.setViewportSize({width:1120,height:760});
 await page.locator('main').evaluate(el=>el.scrollTop=0);
 await page.screenshot({path:'docs/screenshots/dark-settings.png'});
 await page.setViewportSize({width:820,height:600});
 await page.locator('main').evaluate(el=>el.scrollTop=el.scrollHeight);
 await page.getByRole('button',{name:/Загрузки/}).click();
 expect(await page.locator('main').evaluate(el=>el.scrollTop)).toBe(0);
});
test('progress updates preserve keyboard focus',async({page})=>{
 await page.getByLabel('Ссылки на видео').fill('https://example.com/video');await page.keyboard.press('Control+Enter');
 const pause=page.getByRole('button',{name:'Приостановить: Тестовая загрузка',exact:true});await pause.focus();
 await page.evaluate(()=>(window as any).notify());await expect(pause).toBeFocused();
 await page.getByLabel('Ссылки на видео').fill('https://example.com/second');
});
test('YouTube cookie file is opt-in, saved and can be disabled',async({page})=>{
 await page.getByRole('button',{name:'Настройки',exact:true}).click();
 await expect(page.locator('#youtube-cookie-path')).toHaveText('Не выбран');
 await page.getByRole('button',{name:'Выбрать файл',exact:true}).click();
 await page.getByRole('button',{name:'Сохранить',exact:true}).click();
 expect(await page.evaluate(()=>(window as any).testState.settings.youtube_cookie_file)).toBe('C:\\Video-test\\youtube-cookies.txt');
 await page.getByRole('button',{name:'Отключить cookies YouTube',exact:true}).click();
 await page.getByRole('button',{name:'Сохранить',exact:true}).click();
 expect(await page.evaluate(()=>(window as any).testState.settings.youtube_cookie_file)).toBeNull();
});


test('pending add is single-flight and preserves newer input across navigation',async({page})=>{
 const errors:string[]=[];page.on('pageerror',e=>errors.push(e.message));
 await page.evaluate(()=>{
  const w=window as any;const invoke=w.__TAURI_INTERNALS__.invoke;w.addAttempts=0;
  w.__TAURI_INTERNALS__.invoke=async(cmd:string,args:any)=>{
   if(cmd==='add_tasks'){w.addAttempts++;await new Promise(resolve=>w.finishAdd=resolve);}
   return invoke(cmd,args);
  };
 });
 await page.getByLabel('Ссылки на видео').fill('https://example.com/first');
 await page.keyboard.press('Control+Enter');await page.keyboard.press('Control+Enter');
 await page.getByLabel('Ссылки на видео').fill('https://example.com/second');
 await page.getByRole('button',{name:'История',exact:true}).click();
 await page.evaluate(()=>(window as any).finishAdd());
 await expect(page.locator('#toast')).toContainText('Добавлено');
 await page.getByRole('button',{name:/Загрузки/}).click();
 await expect(page.getByLabel('Ссылки на видео')).toHaveValue('https://example.com/second');
 expect(await page.evaluate(()=>(window as any).addAttempts)).toBe(1);
 expect(errors).toEqual([]);
});

test('late preview is invalidated by navigation and composer options survive',async({page})=>{
 await page.getByLabel('Ссылки на видео').fill('https://example.com/slow');
 await page.getByLabel('Формат',{exact:true}).selectOption('mp3');
 await expect(page.getByLabel('Качество',{exact:true})).toBeHidden();
 await page.getByRole('button',{name:'Получить предпросмотр'}).click();
 await page.getByRole('button',{name:'История',exact:true}).click();
 await page.getByRole('button',{name:/Загрузки/}).click();
 await expect(page.getByLabel('Ссылки на видео')).toHaveValue('https://example.com/slow');
 await expect(page.getByLabel('Формат',{exact:true})).toHaveValue('mp3');
 await page.waitForTimeout(1700);
 await expect(page.locator('.preview-card')).toHaveCount(0);
});

test('late snapshots cannot roll back state and task focus follows action changes',async({page})=>{
 await page.getByLabel('Ссылки на видео').fill('https://example.com/video');
 await page.keyboard.press('Control+Enter');
 await expect(page.locator('#add')).toBeEnabled();
 await page.evaluate(()=>{
  const w=window as any;const invoke=w.__TAURI_INTERNALS__.invoke;
  w.__TAURI_INTERNALS__.invoke=async(cmd:string,args:any)=>{
   if(cmd==='get_state'){
    const snapshot=structuredClone(w.testState);
    return new Promise(resolve=>w.finishSnapshot=()=>resolve(snapshot));
   }
   return invoke(cmd,args);
  };
 });
 await page.getByRole('button',{name:'Приостановить: Тестовая загрузка',exact:true}).focus();
 await page.keyboard.press('Enter');
 await expect(page.getByRole('button',{name:'Продолжить: Тестовая загрузка',exact:true})).toBeFocused();
 await page.evaluate(()=>{const w=window as any;w.testState.tasks[0].state='completed';w.notify();w.finishSnapshot();});
 await expect(page.getByRole('button',{name:'Открыть файл: Тестовая загрузка',exact:true})).toBeVisible();
 await expect(page.getByRole('button',{name:'Продолжить: Тестовая загрузка',exact:true})).toHaveCount(0);
});

test('progress semantics and compact two-line titles remain readable',async({page})=>{
 await page.setViewportSize({width:820,height:600});
 await page.evaluate(()=>{
  const w=window as any;
  w.testState.settings.theme='dark';
  w.testState.tasks=[{id:'long',title:'Длинное название видео — теперь видна вторая строка с важной частью названия',source:'example.com',state:'downloading',options:{format:'mp4',quality:1080},created:0,progress:42,speed:2000000,eta:60,error:null,cover_id:null,duration:185}];w.notify();
 });
 await expect(page.getByRole('progressbar')).toHaveAttribute('aria-valuenow','42');
 await expect(page.getByRole('button',{name:'Все',exact:true})).toHaveAttribute('aria-pressed','true');
 await expect(page.locator('[data-page="downloads"]')).toHaveAttribute('aria-current','page');
 expect(await page.locator('.task-title-row h3').evaluate(el=>el.getBoundingClientRect().height)).toBeGreaterThan(30);
 await page.screenshot({path:'docs/screenshots/review-compact-title.png'});
});

for(const errors of [false,true])test(`add completion after returning to composer: errors=${errors}`,async({page})=>{
 await page.evaluate(()=>{
  const w=window as any;const invoke=w.__TAURI_INTERNALS__.invoke;
  w.__TAURI_INTERNALS__.invoke=async(cmd:string,args:any)=>{
   if(cmd==='add_tasks')await new Promise(resolve=>w.finishAdd=resolve);
   return invoke(cmd,args);
  };
 });
 const input='https://example.com/first'+(errors?'\nbad':'');
 await page.getByLabel('Ссылки на видео').fill(input);await page.keyboard.press('Control+Enter');
 await page.getByRole('button',{name:'История',exact:true}).click();
 await page.getByRole('button',{name:/Загрузки/}).click();
 await page.evaluate(()=>(window as any).finishAdd());
 await expect(page.locator('#add')).toBeEnabled();
 await expect(page.getByLabel('Ссылки на видео')).toHaveValue(errors?input:'');
 if(errors)await expect(page.getByText('Строка 2: Некорректная ссылка')).toBeVisible();
 await page.getByRole('button',{name:'История',exact:true}).click();
 await page.getByRole('button',{name:/Загрузки/}).click();
 await expect(page.getByLabel('Ссылки на видео')).toHaveValue(errors?input:'');
 if(errors)await expect(page.getByText('Строка 2: Некорректная ссылка')).toBeVisible();
});


test('format preferences survive restart and source variants select a quality ceiling',async({page})=>{
 await page.evaluate(()=>{const w=window as any;w.previewTitle='Пример видео — доступные форматы';w.testState.settings.theme='dark';w.notify();});
 await expect(page.getByLabel('Формат',{exact:true})).toHaveValue('mp4');
 await expect(page.getByLabel('Качество',{exact:true})).toHaveValue('720');
 await page.getByLabel('Ссылки на видео').fill('https://example.com/fast');
 await page.getByRole('button',{name:'Получить предпросмотр'}).click();
 await page.locator('.format-details summary').click();
 await page.setViewportSize({width:820,height:600});
 await page.screenshot({path:'docs/screenshots/source-formats-minimum.png'});
 const choice=page.getByRole('button',{name:/1440p · WEBM/});
 await expect(choice).toContainText('≈');await expect(choice).toContainText('без звука');
 await choice.click();
 await expect(page.getByLabel('Качество',{exact:true})).toHaveValue('1440');
 await expect(page.getByLabel('Формат',{exact:true})).toHaveValue('video');
 await expect.poll(()=>page.evaluate(()=>JSON.parse(localStorage.getItem('test-options')!).quality)).toBe(1440);
 await page.reload();
 await expect(page.getByLabel('Качество',{exact:true})).toHaveValue('1440');
 await expect(page.getByLabel('Формат',{exact:true})).toHaveValue('video');
});

test('production maintenance has no standalone engine actions',async({page})=>{
 await page.evaluate(()=>{(window as any).disableEngineUpdates=true;});
 await page.getByRole('button',{name:'Настройки',exact:true}).click();
 await expect(page.getByText('Загрузчик обновляется вместе с Flow.',{exact:true})).toBeVisible();
 for(const action of ['check','install','rollback'])await expect(page.locator(`[data-maint="${action}"]`)).toBeHidden();
 await expect(page.locator('#storage-size')).toBeVisible();
 expect(await page.evaluate(()=>(window as any).calls.filter((c:any)=>c.cmd==='engine_update'))).toEqual([]);
});

test('maintenance updates and cleans explicitly without changing settings draft',async({page})=>{
 await page.getByRole('button',{name:'Настройки',exact:true}).click();
 await expect(page.locator('#storage-size')).toContainText('Можно очистить');
 await page.evaluate(()=>{const w=window as any;w.testState.settings.theme='dark';w.notify();});
 await page.getByLabel('Скорость одной загрузки').fill('777');
 await page.getByRole('button',{name:'Проверить обновления',exact:true}).click();
 await expect(page.getByRole('button',{name:'Обновить',exact:true})).toBeEnabled();
 await page.getByRole('button',{name:'Обновить',exact:true}).click();
 await expect(page.locator('#engine-message')).toHaveText('Загрузчик обновлён.');
 await expect(page.getByRole('button',{name:'Вернуть предыдущую',exact:true})).toBeEnabled();
 await page.getByRole('button',{name:'Очистить ненужное',exact:true}).click();
 await expect(page.locator('#storage-message')).toContainText('Освобождено');
 await expect(page.getByRole('button',{name:'Очистить ненужное',exact:true})).toBeDisabled();
 await expect(page.getByLabel('Скорость одной загрузки')).toHaveValue('777');
 await page.setViewportSize({width:820,height:600});
 await page.locator('#maintenance').scrollIntoViewIfNeeded();
 expect(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth)).toBe(true);
 await page.screenshot({path:'docs/screenshots/maintenance-minimum.png'});
});

test('maintenance failures are recoverable and completed rows show actual file details',async({page})=>{
 await page.evaluate(()=>{
  const w=window as any;const invoke=w.__TAURI_INTERNALS__.invoke;
  w.__TAURI_INTERNALS__.invoke=async(cmd:string,args:any)=>{
   if(cmd==='engine_update'&&args.action==='check')throw 'Нет соединения. Повторите позже.';
   return invoke(cmd,args);
  };
 });
 await page.getByRole('button',{name:'Настройки',exact:true}).click();
 await expect(page.locator('#storage-size')).toContainText('Можно очистить');
 await page.getByRole('button',{name:'Проверить обновления',exact:true}).click();
 await expect(page.locator('#engine-message')).toContainText('Нет соединения');
 await expect(page.getByRole('button',{name:'Проверить обновления',exact:true})).toBeEnabled();
 await page.getByRole('button',{name:/Загрузки/}).click();
 await page.getByLabel('Ссылки на видео').fill('https://example.com/video');await page.keyboard.press('Control+Enter');
 await expect(page.locator('#add')).toBeEnabled();
 await page.evaluate(()=>{const w=window as any;Object.assign(w.testState.tasks[0],{state:'completed',final_path:'C:/Videos/clip.mp4',file_info:{size_bytes:10485760,container:'mov,mp4,m4a',width:1280,height:720,video_codec:'h264',audio_codec:'aac'}});w.notify();});
 await expect(page.locator('.task-meta')).toContainText('720p · MP4 · 10.0 МБ');
});


test('one preview request is enough and a missing preview never blocks adding',async({page})=>{
 await page.evaluate(()=>{
  const w=window as any;const invoke=w.__TAURI_INTERNALS__.invoke;w.previewAttempts=0;
  w.__TAURI_INTERNALS__.invoke=async(cmd:string,args:any)=>{
   if(cmd==='preview'){w.previewAttempts++;return new Promise((_res,reject)=>w.failPreview=()=>reject('Предпросмотр недоступен.'));}
   return invoke(cmd,args);
  };
 });
 await page.getByLabel('Ссылки на видео').fill('https://example.com/preview-unavailable');
 const preview=page.getByRole('button',{name:'Получить предпросмотр'});
 await preview.click();await preview.click();
 expect(await page.evaluate(()=>(window as any).previewAttempts)).toBe(1);
 const add=page.getByRole('button',{name:'Добавить',exact:true});
 await expect(add).toBeEnabled();
 await page.evaluate(()=>(window as any).failPreview());
 await expect(page.getByText('Ссылку всё равно можно добавить.',{exact:false})).toBeVisible();
 await add.click();
 await expect(page.getByText('Тестовая загрузка',{exact:true})).toBeVisible();
});


test('Flow uses Windows default, allows an override, and keeps it across restart',async({page})=>{
 await expect(page).toHaveTitle('Flow');
 await page.evaluate(()=>sessionStorage.setItem('test-system-language','en'));
 await page.reload();
 await expect(page.getByRole('heading',{name:'Downloads',exact:true})).toBeVisible();
 await expect(page.getByRole('button',{name:'Add',exact:true})).toBeVisible();
 await page.getByRole('button',{name:'Settings',exact:true}).click();
 await page.getByLabel('Interface language').selectOption('ru');
 await page.getByRole('button',{name:'Save',exact:true}).click();
 await expect(page.getByRole('heading',{name:'Настройки',exact:true})).toBeVisible();
 await page.reload();
 await expect(page.getByRole('heading',{name:'Загрузки',exact:true})).toBeVisible();
 await page.getByRole('button',{name:'Настройки',exact:true}).click();
 await expect(page.getByLabel('Язык интерфейса')).toHaveValue('ru');
 await page.getByLabel('Язык интерфейса').selectOption('system');
 await page.getByRole('button',{name:'Сохранить',exact:true}).click();
 await expect(page.getByRole('heading',{name:'Settings',exact:true})).toBeVisible();
 await expect(page.locator('html')).toHaveAttribute('lang','en');
});


test('China defaults to Simplified Chinese and keeps a manual override',async({page})=>{
 await page.evaluate(()=>sessionStorage.setItem('test-system-language','zh-CN'));
 await page.reload();
 await expect(page.locator('html')).toHaveAttribute('lang','zh-CN');
 await expect(page.getByRole('heading',{name:'下载',exact:true})).toBeVisible();
 await expect(page.getByRole('button',{name:'添加',exact:true})).toBeVisible();
 await page.getByRole('button',{name:'设置',exact:true}).click();
 await expect(page.getByLabel('界面语言')).toHaveValue('system');
 await expect(page.getByRole('heading',{name:'维护',exact:true})).toBeVisible();
 await page.getByLabel('界面语言').selectOption('en');
 await page.getByRole('button',{name:'保存',exact:true}).click();
 await expect(page.getByRole('heading',{name:'Settings',exact:true})).toBeVisible();
 await page.reload();
 await expect(page.getByRole('heading',{name:'Downloads',exact:true})).toBeVisible();
});

test('settings dropdown arrows align with the composer and keep native keyboard controls', async ({page}) => {
 const mainArrow = await page.locator('.composer-controls .options > label').first().evaluate(el => {
  const arrow = getComputedStyle(el, '::after');
  return [arrow.insetInlineEnd, arrow.width, arrow.height, arrow.transform];
 });
 expect(mainArrow[0]).toBe('14px');
 await page.locator('.sidebar button').filter({hasText: 'Настройки'}).click();
 const wrappers = page.locator('.settings-select');
 await expect(wrappers).toHaveCount(4);
 for (const width of [1120, 820]) {
  await page.setViewportSize({width, height: 760});
  const styles = await wrappers.evaluateAll(elements => elements.map(el => {
   const arrow = getComputedStyle(el, '::after');
   const control = el.querySelector('select')!;
   return {
    arrow: [arrow.insetInlineEnd, arrow.width, arrow.height, arrow.transform],
    centered: Math.abs(parseFloat(arrow.insetBlockStart) - el.getBoundingClientRect().height / 2) < 0.5,
    padding: getComputedStyle(control).paddingInlineEnd,
    right: control.getBoundingClientRect().right,
    appearance: getComputedStyle(control).appearance
   };
  }));
  for (const style of styles) {
   expect(style.arrow).toEqual(mainArrow);
   expect(style.centered).toBe(true);
   expect(style.padding).toBe('34px');
   expect(style.appearance).toBe('none');
   expect(style.right).toBeCloseTo(styles[0].right);
  }
 }
 const parallel = page.locator('#parallel');
 await parallel.focus();
 await page.keyboard.press('ArrowDown');
 await expect(parallel).toHaveValue('3');
 await page.emulateMedia({forcedColors:'active'});
 await expect(parallel).toHaveCSS('appearance', 'auto');
 expect(await wrappers.first().evaluate(el => getComputedStyle(el,'::after').display)).toBe('none');
});
