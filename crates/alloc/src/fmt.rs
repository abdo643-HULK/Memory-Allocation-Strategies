use saga_core::fmt::Arguments;

use crate::{Allocator, string};

#[cfg(not(no_global_oom_handling))]
#[must_use]
#[inline]
pub fn format(args: Arguments<'_>) -> string::String { format_in(args, crate::allocator::Global) }

#[cfg(not(no_global_oom_handling))]
#[must_use]
#[inline]
pub fn format_in<A: Allocator>(args: Arguments<'_>, alloc: A) -> string::String<A> {
	use saga_core::fmt::Write;

	fn format_inner<A: Allocator>(args: Arguments<'_>, alloc: A) -> string::String<A> {
		// let capacity = args.estimated_capacity();
		// let mut output = string::String::with_capacity_in(capacity, alloc);
		let mut output = string::String::new_in(alloc);
		output
			.write_fmt(args)
			.expect("a formatting trait implementation returned an error when the underlying stream did not");
		output
	}

	match args.as_str() {
		Some(s) => crate::borrow::ToOwnedIn::to_owned_in(s, alloc),
		None => format_inner(args, alloc),
	}
}
