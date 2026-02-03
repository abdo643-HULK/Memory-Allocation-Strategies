// NOTE: Until https://doc.rust-lang.org/std/intrinsics/fn.breakpoint.html becomes stable, we have to use inline assembly to implement a breakpoint macro.
// https://en.cppreference.com/w/cpp/utility/breakpoint.html
// __builtin_trap(); // gcc
// __builtin_debugtrap(); // clang
// __debugbreak(); // msvc
#[macro_export]
macro_rules! breakpoint {
    () => {
		use core::arch::asm;

        unsafe {
			if cfg!(target_arch = "x86_64") || cfg!(target_arch = "x86") {
				// x86/x86_64
            	asm!("int3"::);
			} else if cfg!(target_arch = "arm") && cfg!(target_vendor = "apple") {
				// armv7 (apple)
				asm!("trap"::);
			}  else if cfg!(target_arch = "aarch64") && cfg!(target_vendor = "apple") {
				// aarch64 (apple)
				// https://developer.apple.com/documentation/xcode/sigtrap_sigill
				// libc::kill(libc::getpid(), libc::SIGINT);
				// libc::raise(libc::SIGTRAP);
			} else if cfg!(target_arch = "aarch64") {
				// aarch64
				asm!("brk #0F000"::);
			} else if cfg!(target_arch = "arm") {
				// armv7
				asm!("bkpt #0"::);

			} else if cfg!(target_arch = "powerpc") {
				// powerpc
				asm!("trap"::);

			} else if cfg!(target_arch = "wasm32") ||  else if cfg!(target_arch = "wasm64") {
				// wasm32/wasm64
				asm!("unreachable"::);

			} else if cfg!(target_arch = "riscv64") || cfg!(target_arch = "riscv32") {
				// riscv64
				asm!("ebreak"::);
			}

			// Unreal Engine:
			// if cfg!(unix) && !cfg!(target_vendor = "apple") {
			// 	match cfg!(target_arch = "x86_64") || cfg!(target_arch = "x86") {
			// 		true => asm!("int3"::),
			// 		false => libc::raise(libc::SIGTRAP),
			// 	}
			// } else if cfg!(windows) {
			// Q: Why is there a __nop() before __debugbreak()?
			// A: VS' debug engine has a bug where it will silently swallow explicit
			// breakpoint interrupts when single-step debugging either line-by-line or
			// over call instructions. This can hide legitimate reasons to trap. Asserts
			// for example, which can appear as if the did not fire, leaving a programmer
			// unknowingly debugging an undefined process.
			// (__nop(), __debugbreak())
			// } else if cfg!(target_vendor = "apple") {
			//  __builtin_debugtrap()
			// }

            // For whatever reason, debuggers will show the paused line as the
            // next one after the int3, so we have this dummy line here for
            // ergonomics.
            let _ = 1;
        }
    };
    ($e:expr) => {
        if $e {
            breakpoint!();
        }
    };
}

// __builtin_trap()
// __builtin_arm_trap(const unsigned short payload)
// __builtin_verbose_trap(const char *category, const char *reason)
