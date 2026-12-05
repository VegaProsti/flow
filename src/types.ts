export type TaskState='queued'|'preparing'|'downloading'|'processing'|'paused'|'cancelled'|'completed'|'failed';
export interface Options { quality:number; format:string }
export interface Settings {folder:string;parallel:number;rate_kib:number;naming:string;theme:string;youtube_cookie_file:string|null;default_options?:Options}
export interface MediaMetadata {title:string;source:string;duration:number|null;cover_id:string|null;formats?:MediaFormat[]}
export interface Task extends MediaMetadata {id:string;url:string;options:Options;folder:string;state:TaskState;progress:number|null;speed:number|null;eta:number|null;error:string|null;final_path:string|null;created:number;file_info?:FileInfo|null}
export interface Snapshot {revision:number;settings:Settings;tasks:Task[];queue_paused:boolean;notice:string|null}
export interface BatchResult {added:string[];errors:{line:number;message:string}[]}

export interface MediaFormat {height:number;ext:string;size_bytes:number|null;approximate:boolean;video_only:boolean}
export interface FileInfo {size_bytes:number;container:string;width:number|null;height:number|null;video_codec:string|null;audio_codec:string|null}
export interface UpdateInfo {current:string;latest:string|null;can_rollback:boolean;update_available:boolean}
export interface StorageInfo {temporary_bytes:number;cover_bytes:number;reclaimable_bytes:number;removed_bytes:number}
