//! Host text provider: a C program installs the text measurer and line
//! wrapper the core uses for every text node (the `text.layout.native`
//! embedding, docs/BACKENDS.md). With it installed the core emits TEXT_RUN
//! for text, and the program's renderer paints those runs with the same
//! provider; other operations still go through `pocket_raster_draw_op`.
use alloc::{boxed::Box, vec, vec::Vec};
use core::ffi::c_void;
use pocket_drivers::abi::*;
use pocket_runtime::abi::Handle;

/// `(context, utf8, length, slot, tracking, line_height, out[2]) -> status`.
/// Writes the widest line and the total height in logical px. line_height
/// NaN means the provider's default for the slot.
pub type PocketTextMeasureFn =
    unsafe extern "C" fn(*mut c_void, *const u8, usize, u32, f32, f32, *mut f32) -> i32;
/// `(context, utf8, length, slot, max_width, breaks, capacity, count) -> status`.
/// Writes ascending soft-break positions in UTF-16 code units. When count
/// exceeds capacity the caller retries with a buffer of count entries.
pub type PocketTextWrapFn =
    unsafe extern "C" fn(*mut c_void, *const u8, usize, u32, f32, *mut u32, usize, *mut usize) -> i32;

#[repr(C)]
pub struct PocketTextProviderV1 {
    pub struct_size: usize,
    pub measure: Option<PocketTextMeasureFn>,
    pub wrap: Option<PocketTextWrapFn>,
}

/// # Safety
/// runtime is live and configuring; provider supplies its announced prefix;
/// context and the callbacks stay valid until the runtime is destroyed.
#[no_mangle]
pub unsafe extern "C" fn pocket_runtime_set_text_provider(
    runtime: *mut PocketRuntime,
    provider: *const PocketTextProviderV1,
    context: *mut c_void,
) -> i32 {
    let Some(handle) = (unsafe { Handle::from_raw(runtime) }) else {
        return POCKET_STATUS_INVALID;
    };
    if provider.is_null() {
        return POCKET_STATUS_INVALID;
    }
    let provider = unsafe { &*provider };
    if provider.struct_size < core::mem::size_of::<PocketTextProviderV1>() {
        return POCKET_STATUS_INVALID;
    }
    let Some(measure) = provider.measure else {
        return POCKET_STATUS_INVALID;
    };
    let context = context as usize;
    let measure_fn: Box<dyn Fn(&str, u8, f32, f32) -> (f32, f32)> =
        Box::new(move |text: &str, slot: u8, tracking: f32, line_height: f32| {
            let mut out = [0.0f32; 2];
            let status = unsafe {
                measure(
                    context as *mut c_void,
                    text.as_ptr(),
                    text.len(),
                    slot as u32,
                    tracking,
                    line_height,
                    out.as_mut_ptr(),
                )
            };
            if status == POCKET_STATUS_OK { (out[0], out[1]) } else { (0.0, 0.0) }
        });
    let wrap_fn: Option<Box<dyn Fn(&str, u8, f32) -> Vec<u32>>> = provider.wrap.map(|wrap| {
        Box::new(move |text: &str, slot: u8, max_width: f32| {
            let mut breaks = vec![0u32; 64];
            loop {
                let mut count = 0usize;
                let status = unsafe {
                    wrap(
                        context as *mut c_void,
                        text.as_ptr(),
                        text.len(),
                        slot as u32,
                        max_width,
                        breaks.as_mut_ptr(),
                        breaks.len(),
                        &mut count,
                    )
                };
                if status != POCKET_STATUS_OK {
                    return Vec::new();
                }
                if count <= breaks.len() {
                    breaks.truncate(count);
                    return breaks;
                }
                breaks.resize(count, 0);
            }
        }) as Box<dyn Fn(&str, u8, f32) -> Vec<u32>>
    });
    match handle.with_runtime(|runtime| runtime.set_text_provider(measure_fn, wrap_fn)) {
        Ok(()) => POCKET_STATUS_OK,
        Err(_) => POCKET_STATUS_INVALID,
    }
}
