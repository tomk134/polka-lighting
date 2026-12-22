//! Beer RR on the title's side (larp-more-better v0.8.1, GPL-3.0-or-later): the title traces its
//! reflections at full size and hands them on unfiltered, for DLSS Ray Reconstruction to clean
//! (`larp_gpu::rrraw`). `LARP_RR_RAW=1` at the start.
//!
//! The option `rr_raw` and its key switch it while the game runs. As in larp-more-better's hooked
//! route the full size stays in both states: the title makes its buffers for it once. The rest is
//! decided at the start of each title frame ([`frame`]): whether the title takes reflections from
//! the screen, its own filter passes, and its own history. No code is written while the title runs.

use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU8, AtomicUsize, Ordering::Relaxed};

use larp_gpu::rrraw::{ArmReport, TitleMode};

struct Site {
    name: &'static str,
    rva: usize,
    stock: &'static [u8],
    raw: &'static [u8],
}

const HALF_GRID: &[u8] = &[1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0];
const FULL_GRID: &[u8] = &[0; 12];

/// The title's own filter passes, how many.
const SR_SPATIAL: usize = 0x06B4_E030;
/// Set, the title's next frame update drops its history of the reflections, and clears it.
const REFL_CUT: usize = 0x06B4_E038;

/// The title's choice between the screen and the rays for one reflection pass:
/// `vmovss xmm0, [input]; vucomiss xmm0, [one]; setae al`.
const TRACE: usize = 0x0359_2869;
const TRACE_STOCK: [u8; 19] = [
    0xc5, 0xfa, 0x10, 0x05, 0x4b, 0x90, 0x5b, 0x07, 0xc5, 0xf8, 0x2e, 0x05, 0x5f, 0x46, 0xa3, 0x02, 0x0f, 0x93, 0xc0,
];
const TRACE_INPUT: i32 = 0x0AB4_B8BC;
const TRACE_ONE: i32 = 0x05FC_6ED8;

/// The title's update of its reflections, once at the start of each of its frames.
const FRAME_UPDATE: usize = 0x0022_AEE0;
const FRAME_UPDATE_ENTRY: [u8; 6] = [0x56, 0x53, 0x48, 0x83, 0xec, 0x28];

const SITES: [Site; 4] = [
    // The reflections are traced at the render size, not at half of it.
    Site {
        name: "upscale_store",
        rva: 0x015E_B674,
        stock: &[0x0f, 0x97, 0x05, 0xdd, 0x28, 0x56, 0x05],
        raw: &[0xc6, 0x05, 0xdd, 0x28, 0x56, 0x05, 0x00],
    },
    Site { name: "grid_low", rva: 0x06B4_D780, stock: HALF_GRID, raw: FULL_GRID },
    Site { name: "grid_medium", rva: 0x06B4_D880, stock: HALF_GRID, raw: FULL_GRID },
    Site { name: "grid_high", rva: 0x06B4_D980, stock: HALF_GRID, raw: FULL_GRID },
];

static ARMED: AtomicBool = AtomicBool::new(false);
static BASE: AtomicUsize = AtomicUsize::new(0);
/// Whether the frame being made is raw. The title's code reads it ([`trace_stub`]).
static RAW: AtomicU8 = AtomicU8::new(0);
/// The title's own filter passes, from before a raw frame took them out.
static OWN_SPATIAL: AtomicI32 = AtomicI32::new(0);

/// Whether the title can hand its reflections on unfiltered in this run.
pub fn armed() -> bool {
    ARMED.load(Relaxed)
}

/// What stands for [`TRACE_STOCK`]: the same comparison, answered with "trace it" while `flag` is not 0.
/// It uses rcx, which the title writes next.
fn trace_stub(base: usize, flag: usize) -> Vec<u8> {
    let mut code = vec![0x48, 0xb9]; // mov rcx, base
    code.extend((base as u64).to_le_bytes());
    code.extend([0xc5, 0xfa, 0x10, 0x81]); // vmovss xmm0, [rcx + input]
    code.extend(TRACE_INPUT.to_le_bytes());
    code.extend([0xc5, 0xf8, 0x2e, 0x81]); // vucomiss xmm0, [rcx + one]
    code.extend(TRACE_ONE.to_le_bytes());
    code.extend([0x0f, 0x93, 0xc0]); // setae al
    code.extend([0x48, 0xb9]); // mov rcx, flag
    code.extend((flag as u64).to_le_bytes());
    // mov cl, [rcx]; not cl; and al, cl; ret: al, 0 or 1, stays while the flag is 0; else it is 0.
    code.extend([0x8a, 0x09, 0xf6, 0xd1, 0x20, 0xc8, 0xc3]);
    code
}

/// At the start of the title's update of its reflections, each frame, on its thread.
unsafe extern "C" fn frame(_regs: *mut larp_loader::callhook::Regs) {
    if !armed() {
        return;
    }
    let base = BASE.load(Relaxed);
    let raw = larp_gpu::rrraw::take_live();
    RAW.store(raw.into(), Relaxed);
    // SAFETY: two words of the title's data, by contract; it writes them on this thread, and at
    // its frame reset, which no frame runs beside.
    unsafe { apply(raw, (base + SR_SPATIAL) as *mut i32, (base + REFL_CUT) as *mut u8) };
}

/// # Safety
/// Both must be valid.
unsafe fn apply(raw: bool, spatial: *mut i32, cut: *mut u8) {
    // SAFETY: the caller's.
    unsafe {
        let now = spatial.read_volatile();
        if raw {
            if now != 0 {
                OWN_SPATIAL.store(now, Relaxed);
                spatial.write_volatile(0);
            }
            cut.write_volatile(1);
        } else {
            let own = OWN_SPATIAL.swap(0, Relaxed);
            if now == 0 && own != 0 {
                spatial.write_volatile(own);
            }
        }
    }
}

/// Before the title's threads start. An error: a patch that failed could not be taken back.
///
/// # Safety
/// `base` must be the mapped retail title, with nothing of it running.
pub unsafe fn arm_at_boot(base: usize, reconstruction: bool) -> Result<(), String> {
    if !larp_gpu::rrraw::requested() {
        return Ok(());
    }
    let refuse = |reason: &'static str| {
        larp_gpu::rrraw::arm(ArmReport { sites: 0, hooks: 0, title: TitleMode::Beer, reason });
    };
    if !reconstruction {
        println!("beer rr        off: it needs DLSS with Ray Reconstruction on at the start");
        refuse("no_ray_reconstruction");
        return Ok(());
    }
    // SAFETY: the caller's mapped image, which holds every site.
    let found = |site: &Site| unsafe { std::slice::from_raw_parts((base + site.rva) as *const u8, site.stock.len()) };
    if let Some(site) = SITES.iter().find(|site| found(site) != site.stock) {
        println!("beer rr        off: {} at title+{:#x} is not the retail game's ({:02x?})", site.name, site.rva, found(site));
        refuse("site_mismatch");
        return Ok(());
    }
    // These two first, while nothing has to be taken back: they change nothing until it is armed.
    // SAFETY: the caller's; `hook_entry` checks the bytes, which are whole instructions no code
    // jumps into.
    if let Err(error) =
        unsafe { larp_loader::callhook::hook_entry(base + FRAME_UPDATE, &FRAME_UPDATE_ENTRY, frame) }
    {
        println!("beer rr        off: the title's update of its reflections not hooked: {error}");
        refuse("no_frame_hook");
        return Ok(());
    }
    // SAFETY: the caller's; `call_stub` checks the bytes, which are whole instructions the title
    // only enters at their first, and the stub leaves what it still needs.
    if let Err(error) =
        unsafe { larp_loader::call_stub(base + TRACE, &TRACE_STOCK, &trace_stub(base, RAW.as_ptr() as usize)) }
    {
        println!("beer rr        off: the choice of the trace at title+{TRACE:#x} not placed: {error}");
        refuse("trace_stub");
        return Ok(());
    }
    for (at, site) in SITES.iter().enumerate() {
        // SAFETY: the caller's; the bytes there were just checked.
        if let Err(error) = unsafe { larp_loader::patch(base + site.rva, site.stock, site.raw) } {
            println!("beer rr        off: {} at title+{:#x} not placed: {error}", site.name, site.rva);
            for done in &SITES[..at] {
                // SAFETY: as above; these hold what was written now.
                unsafe { larp_loader::patch(base + done.rva, done.raw, done.stock) }
                    .map_err(|error| format!("Beer RR: {} could not be taken back: {error}", done.name))?;
            }
            refuse("patch_failed");
            return Ok(());
        }
    }
    BASE.store(base, Relaxed);
    ARMED.store(true, Relaxed);
    let report = ArmReport { sites: ArmReport::ALL_SITES, hooks: 0, title: TitleMode::Beer, reason: "ok" };
    if larp_gpu::rrraw::arm(report) {
        println!("beer rr        on: unfiltered reflections at the render size, cleaned by Ray Reconstruction (F12 switches)");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The stub stands on its own but for the two words of the title and the flag.
    #[test]
    fn the_stub_answers_as_the_title_does_unless_the_frame_is_raw() {
        let (input, one) = (TRACE_INPUT as usize, TRACE_ONE as usize);
        // The title's displacements lead to the two words the stub reads.
        let target = |at: usize, end: usize| {
            TRACE + end + i32::from_le_bytes(TRACE_STOCK[at..at + 4].try_into().unwrap()) as usize
        };
        assert_eq!((target(4, 8), target(12, 16)), (input, one));
        // Two words at those distances from a base, without the image between them.
        static WORDS: [f32; 3] = [0.0, 1.0, 2.0];
        let mut code = trace_stub(0, 0);
        assert!(code.len() <= 48);
        let base = WORDS.as_ptr() as u64;
        code[2..10].copy_from_slice(&base.to_le_bytes());
        code[18 + 4..18 + 8].copy_from_slice(&4i32.to_le_bytes());
        for (value, raw) in [(0usize, 0u8), (1, 0), (2, 0), (0, 1), (1, 1), (2, 1)] {
            let mut code = code.clone();
            code[14..18].copy_from_slice(&(value as i32 * 4).to_le_bytes());
            code[31..39].copy_from_slice(&(std::ptr::from_ref(&raw) as u64).to_le_bytes());
            // SAFETY: a page of our own, with our code, which returns in al and reads the words above.
            let answer = unsafe {
                use windows_sys::Win32::System::Memory::{
                    MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualFree,
                };
                let page = VirtualAlloc(std::ptr::null(), code.len(), MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
                assert!(!page.is_null());
                std::ptr::copy_nonoverlapping(code.as_ptr(), page.cast::<u8>(), code.len());
                let answer = std::mem::transmute::<*mut std::ffi::c_void, extern "win64" fn() -> u8>(page)();
                VirtualFree(page, 0, MEM_RELEASE);
                answer
            };
            assert_eq!(answer, u8::from(value >= 1 && raw == 0), "value {value} raw {raw}");
        }
    }

    #[test]
    fn a_raw_frame_takes_the_titles_filter_out_and_the_next_other_one_puts_it_back() {
        let (mut spatial, mut cut) = (2i32, 0u8);
        let mut step = |raw| {
            // SAFETY: two locals.
            unsafe { apply(raw, &mut spatial, &mut cut) };
            (spatial, std::mem::take(&mut cut))
        };
        assert_eq!(step(false), (2, 0));
        assert_eq!(step(true), (0, 1));
        assert_eq!(step(true), (0, 1));
        assert_eq!(step(false), (2, 0));
        assert_eq!(step(false), (2, 0));
        // A title that filters nothing is left so.
        spatial = 0;
        let mut step = |raw| {
            // SAFETY: two locals.
            unsafe { apply(raw, &mut spatial, &mut cut) };
            spatial
        };
        assert_eq!([step(false), step(true), step(false)], [0; 3]);
    }

    #[test]
    fn every_patch_keeps_the_length_and_no_two_overlap() {
        for site in &SITES {
            assert_eq!(site.stock.len(), site.raw.len(), "{}", site.name);
            assert_ne!(site.stock, site.raw, "{}", site.name);
        }
        for (i, a) in SITES.iter().enumerate() {
            for b in &SITES[i + 1..] {
                assert!(a.rva + a.stock.len() <= b.rva || b.rva + b.stock.len() <= a.rva, "{} and {}", a.name, b.name);
            }
        }
    }
}
