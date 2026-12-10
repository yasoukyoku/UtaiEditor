// Generated from protocol/schema/protocol.json by tools/ci/gen_protocol.py. DO NOT EDIT BY HAND.
// SPDX-License-Identifier: MIT OR Apache-2.0
import type * as T from "./types.js";
import type {RequestMethod, NotificationMethod, ParamsOf, ResultOf} from "./methods.js";
import {encode as encodeValue, WireError} from "./runtime.js";
import {MAX_MESSAGE_BYTES} from "./constants.js";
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
/** Shell adapters call this before dispatch and after receipt on both sides. */
export function checkedUtf8(json:string,limit:number=MAX_MESSAGE_BYTES):Uint8Array {
  const bytes=new TextEncoder().encode(json);
  if(bytes.length>limit)throw Object.assign(new Error("IPC_MESSAGE_TOO_LARGE: shell message exceeds maximum"),{code:"IPC_MESSAGE_TOO_LARGE"});
  return bytes;
}
/** Canonicalize generated data before a shell adapter wraps its JSON-RPC envelope. */
export function encodeBridgeValue(typeName:string,value:unknown,limit:number=MAX_MESSAGE_BYTES):Uint8Array {
  if(!Number.isSafeInteger(limit)||limit<0)throw new WireError("IPC_FRAME_MALFORMED: invalid message limit");
  return checkedUtf8(encodeValue(typeName,value),limit);
}
