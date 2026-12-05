import {localizedError,t as tr,variant} from './language';
import {call} from './api';
import type {UpdateInfo,StorageInfo} from './types';

export function bytes(value:number){
 if(value<1024)return `${value} ${tr('Б')}`;
 if(value<1024**2)return `${(value/1024).toFixed(1)} ${tr('КБ')}`;
 if(value<1024**3)return `${(value/1024**2).toFixed(1)} ${tr('МБ')}`;
 return `${(value/1024**3).toFixed(2)} ${tr('ГБ')}`;
}

export function mountMaintenance(host:HTMLElement){
 host.innerHTML=`<h2>${tr('Обслуживание')}</h2>
 <div class="maintenance-block"><div><h3>${tr('Загрузчик видео')}</h3><p id="engine-version">${tr('Проверяем установленную версию…')}</p><p id="engine-hint" class="hint"></p></div>
 <div id="engine-actions" hidden><div class="maintenance-actions"><button class="button" data-maint="check">${tr('Проверить обновления')}</button><button class="button primary" data-maint="install" disabled>${tr('Обновить')}</button><button class="button subtle" data-maint="rollback" disabled>${tr('Вернуть предыдущую')}</button></div></div>
 <p id="engine-message" class="maintenance-message" role="status"></p></div>
 <div class="maintenance-block"><div><h3>${tr('Временные файлы')}</h3><p id="storage-loading">${tr('Считаем размер…')}</p>
 <dl id="storage-size" class="maintenance-metrics" hidden>
  <div><dt>${tr('Временные')}</dt><dd id="temporary-size"></dd></div>
  <div><dt>${tr('Обложки')}</dt><dd id="cover-size"></dd></div>
  <div><dt>${tr('Можно очистить')}</dt><dd id="reclaimable-size"></dd></div>
 </dl>
 <p class="hint">${tr('Очистка удаляет остатки отменённых задач и неиспользуемые обложки. Готовые файлы и данные для продолжения сохраняются.')}</p></div>
 <div class="maintenance-actions"><button class="button" data-maint="inspect">${tr('Пересчитать')}</button><button class="button" data-maint="clean" disabled>${tr('Очистить ненужное')}</button></div>
 <p id="storage-message" class="maintenance-message" role="status"></p></div>`;
 const el=(id:string)=>host.querySelector<HTMLElement>(id)!;
 const buttons=host.querySelectorAll<HTMLButtonElement>('[data-maint]');
 let busy=false;
 let engineUpdates=false;
 let update:UpdateInfo|undefined;
 let storage:StorageInfo|undefined;
 function controls(){
  for(const button of buttons){
   const action=button.dataset.maint;
   button.disabled=busy
    || (action==='install' && !update?.update_available)
    || (action==='rollback' && !update?.can_rollback)
    || (action==='clean' && !storage?.reclaimable_bytes);
  }
 }
 async function run(action:string){
  const isStorage=['inspect','clean'].includes(action);
  if(busy||(!isStorage&&!engineUpdates))return;
  busy=true;controls();
  const message=el(isStorage?'#storage-message':'#engine-message');
  message.classList.remove('error');
  message.textContent=action==='install'?tr('Загружаем и проверяем обновление…'):action==='rollback'?tr('Возвращаем предыдущую версию…'):action==='clean'?tr('Удаляем ненужные временные файлы…'):tr('Проверяем…');
  try{
   if(isStorage){
    storage=await call<StorageInfo>('storage_info',{clean:action==='clean'});
    if(!host.isConnected)return;
    el('#temporary-size').textContent=bytes(storage.temporary_bytes);
    el('#cover-size').textContent=bytes(storage.cover_bytes);
    el('#reclaimable-size').textContent=bytes(storage.reclaimable_bytes);
    el('#storage-loading').hidden=true;
    el('#storage-size').hidden=false;
    message.textContent=action==='clean'?`${variant('Освобождено','Freed')} ${bytes(storage.removed_bytes)}`:'';
   }else{
    update=await call<UpdateInfo>('engine_update',{action});
    if(!host.isConnected)return;
    el('#engine-version').textContent=`${variant('Установлена','Installed')} ${update.current}${update.latest?` · ${variant('Доступна','Available')} ${update.latest}`:''}`;
    message.textContent=action==='status'?'':action==='rollback'?tr('Предыдущая версия восстановлена.'):action==='install'?tr('Загрузчик обновлён.'):update.update_available?tr('Можно установить новую версию.'):tr('Установлена актуальная версия.');
   }
  }catch(error){if(host.isConnected){message.textContent=localizedError(error);message.classList.add('error');}}
  finally{busy=false;if(host.isConnected)controls();}
 }
 buttons.forEach(button=>button.onclick=()=>void run(button.dataset.maint!));
 void (async()=>{
  engineUpdates=await call<boolean>('engine_updates_enabled').catch(()=>false)===true;
  if(!host.isConnected)return;
  if(engineUpdates){
   el('#engine-actions').hidden=false;
   el('#engine-hint').textContent=tr('Обновления поддержки сайтов · yt-dlp nightly');
   await run('status');
  }else{
   el('#engine-version').textContent=tr('Загрузчик обновляется вместе с Flow.');
  }
  if(host.isConnected)await run('inspect');
 })();
}
