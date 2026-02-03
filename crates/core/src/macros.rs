#[macro_export]
macro_rules! leap {
	($e:expr) => {
		match ($e) {
			Some(e) => e,
			None => return None,
		}
	};
}

#[macro_export]
macro_rules! leap_unwrap {
	($e:expr) => {
		match ($e) {
			Some(e) => e,
			None => panic!("called `Option::unwrap()` on a `None` value"),
		}
	};
}

#[macro_export]
macro_rules! try_err {
	($e:expr $(, $dbg_error_msg:literal)?) => {
		match $e {
			Ok(e) => e,
			Err(err) => return Err(err),
		}
	};
}

#[macro_export]
macro_rules! try_unwrap {
	($e:expr) => {
		match $e {
			Ok(e) => e,
			Err(err) => panic!("called `Result::unwrap()` on an `Err` value"),
		}
	};
}

macro_rules! assert_unsafe_precondition {
    ($message:expr, ($($name:ident:$ty:ty = $arg:expr),*$(,)?) => $e:expr $(,)?) => {
        {
            // This check is inlineable, but not by the MIR inliner.
            // The reason for this is that the MIR inliner is in an exceptionally bad position
            // to think about whether or not to inline this. In MIR, this call is gated behind `debug_assertions`,
            // which will codegen to `false` in release builds. Inlining the check would be wasted work in that case and
            // would be bad for compile times.
            //
            // LLVM on the other hand sees the constant branch, so if it's `false`, it can immediately delete it without
            // inlining the check. If it's `true`, it can inline it and get significantly better performance.
            #[inline]
            const fn precondition_check($($name:$ty),*) {
                if !$e {
                    panic!(
                        concat!("unsafe precondition(s) violated: ", $message)
                    );
                }
            }

            if cfg!(debug_assertions) {
                precondition_check($($arg,)*);
            }
        }
    };
}

pub(crate) use assert_unsafe_precondition;
