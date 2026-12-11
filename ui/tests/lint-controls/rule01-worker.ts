// Rule 1 in a worker source: WebCodecs and Web Audio are banned there too.
export const decoder = new AudioDecoder({ output: () => undefined, error: () => undefined }); // @expect rule1
export const offline = new OfflineAudioContext(1, 1, 44100); // @expect rule1
