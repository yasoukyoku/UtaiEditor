// Rule 1: browser audio, media and speech globals, also through window., self. and globalThis.
export const a = new AudioContext(); // @expect rule1
export const b = window.AudioContext; // @expect rule1
export const c = globalThis.OfflineAudioContext; // @expect rule1
export const d = self.MediaRecorder; // @expect rule1
export const e = speechSynthesis; // @expect rule1
export const f = typeof webkitAudioContext; // @expect rule1
export const g = new Audio(); // @expect rule1 rule2
export const h = RTCPeerConnection; // @expect rule1
