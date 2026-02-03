pub use core::hint::*;

// FIXME: Replace with `core::hint::{likely, unlikely}` once they are stable.
// #[cfg(feature = "nightly")]
// pub use core::intrinsics::{cold_path, likely, unlikely};
#[cfg(not(feature = "nightly"))]
pub use private::{cold_path, invalid_mut, likely, unlikely};

mod private {
	/// Hints to the compiler that given path is cold, i.e., unlikely to be taken. The compiler may
	/// choose to optimize paths that are not cold at the expense of paths that are cold.
	///
	/// # Examples
	///
	/// ```
	/// use core::hint::cold_path;
	///
	/// fn foo(x: &[i32]) {
	///     if let Some(first) = x.get(0) {
	///         // this is the fast path
	///     } else {
	///         // this path is unlikely
	///         cold_path();
	///     }
	/// }
	///
	/// fn bar(x: i32) -> i32 {
	///     match x {
	///         1 => 10,
	///         2 => 100,
	///         3 => { cold_path(); 1000 }, // this branch is unlikely
	///         _ => { cold_path(); 10000 }, // this is also unlikely
	///     }
	/// }
	/// ```
	#[inline(always)]
	#[cold]
	pub const fn cold_path() {}

	/// Hints to the compiler that a branch condition is likely to be true.
	/// Returns the value passed to it.
	///
	/// It can be used with `if` or boolean `match` expressions.
	///
	/// When used outside of a branch condition, it may still influence a nearby branch, but
	/// probably will not have any effect.
	///
	/// It can also be applied to parts of expressions, such as `likely(a) && unlikely(b)`, or to
	/// compound expressions, such as `likely(a && b)`. When applied to compound expressions, it has
	/// the following effect:
	/// ```text
	///     likely(!a) => !unlikely(a)
	///     likely(a && b) => likely(a) && likely(b)
	///     likely(a || b) => a || likely(b)
	/// ```
	///
	/// See also the function [`cold_path()`] which may be more appropriate for idiomatic Rust code.
	///
	/// # Examples
	///
	/// ```
	/// use core::hint::likely;
	///
	/// fn foo(x: i32) {
	///     if likely(x > 0) {
	///         println!("this branch is likely to be taken");
	///     } else {
	///         println!("this branch is unlikely to be taken");
	///     }
	///
	///     match likely(x > 0) {
	///         true => println!("this branch is likely to be taken"),
	///         false => println!("this branch is unlikely to be taken"),
	///     }
	///
	///     // Use outside of a branch condition may still influence a nearby branch
	///     let cond = likely(x != 0);
	///     if cond {
	///         println!("this branch is likely to be taken");
	///     }
	/// }
	/// ```
	///
	///
	#[inline(always)]
	pub const fn likely(b: bool) -> bool {
		match b {
			true => true,
			false => {
				cold_path();
				false
			},
		}
	}

	#[inline(always)]
	pub const fn unlikely(b: bool) -> bool {
		match b {
			true => {
				cold_path();
				true
			},
			false => false,
		}
	}

	#[inline(always)]
	pub const fn invalid_mut<T>(addr: usize) -> *mut T { core::ptr::without_provenance_mut(addr) }
}
