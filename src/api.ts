import {invoke} from '@tauri-apps/api/core';
import {listen} from '@tauri-apps/api/event';
import type {Snapshot} from './types';
export const call=<T>(name:string,args?:Record<string,unknown>):Promise<T>=>invoke<T>(name,args);
export const onEngineSetup=(handler:(s:string)=>void)=>listen<string>('engine-setup-progress',e=>handler(e.payload));
export const onState=(handler:(s:Snapshot)=>void)=>listen<Snapshot>('state-changed',e=>handler(e.payload));
