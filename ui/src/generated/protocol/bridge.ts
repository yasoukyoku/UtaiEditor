// Generated from protocol/schema/protocol.json by tools/ci/gen_protocol.py. DO NOT EDIT BY HAND.
// SPDX-License-Identifier: MIT OR Apache-2.0
import type * as T from "./types.js";
import type {RequestMethod, NotificationMethod, ParamsOf, ResultOf} from "./methods.js";
export interface ClockReader {
  latest(): import("./clock.js").ClockRecord | null;
  onChange(cb:(record:import("./clock.js").ClockRecord)=>void):()=>void;
  stats(): T.ClockReaderStats;
}
export interface QpcMapper {toQpc(perfNowMs:number):number;resync():Promise<T.QpcMapping>;}
export interface WindowBridge {open(params:T.WindowOpen):Promise<T.WindowOpened>;}
export interface AuditionBridge {start(params:T.AuditionStart):Promise<T.Started>;stop(params:T.VoiceOwner):void;}
export interface DiagBridge {inject(params:T.DiagInject):Promise<T.Armed>;onFrame(cb:(qpc:number)=>void):()=>void;}
export interface ShellBridge {
  readonly windowId:string;
  request<M extends RequestMethod>(method:M,params:ParamsOf<M>,opts?:{timeoutMs?:number}):Promise<ResultOf<M>>;
  onNotification<N extends NotificationMethod>(name:N,cb:(params:ParamsOf<N>)=>void):()=>void;
  readonly clock:ClockReader;
  readonly qpc:QpcMapper;
  readonly windows:WindowBridge;
  readonly audition:AuditionBridge;
  readonly diag?:DiagBridge;
}
