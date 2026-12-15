// Only borrowed buffers and atomics are used.
use std::sync::atomic::{AtomicU64, Ordering};
fn copy<'a>(source: &'a [f32], target: &mut [f32], count: &AtomicU64) {
    target.copy_from_slice(source);
    count.fetch_add(1, Ordering::Relaxed);
}

fn precise<'a>(x: &'a [f32]) -> impl Iterator<Item = &'a f32> + use<'a> { let n = 1; x.iter().skip(n) }
fn compare(error: u32, info: u32, x: u32) -> bool { error != 0 && info != x }
pub struct Fields { lock: u8, collect: u8 }
fn field_reads(s: &Fields, x: &Fields) -> u8 { s.lock + x.collect }
use utai_audio_device::rt::WaitResult;
fn inside_rt() { crate::rt::helper(); super::rt::helper(); self::helper(); ::utai_audio_device::rt::poll(); }
fn helper() {}
#[cfg_attr(all(), allow(unused))] mod conditional {}
mod child;
