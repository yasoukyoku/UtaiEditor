// Rule 3: inside the playhead, meter and audition modules, time comes only from the clock record.
export function tick(video: { currentTime: number; playbackRate: number }) {
  const a = performance.now(); // @expect rule3
  const b = Date.now(); // @expect rule3
  return a + b + video.currentTime + video.playbackRate; // @expect rule3 rule3
}
