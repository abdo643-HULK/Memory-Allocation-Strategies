use saga_core::{alloc::Layout, ptr::NonNull};
use saga_sync::{
	AtomicPrimitive,
	atomic::{AtomicI64, AtomicU64, Ordering},
};

// Bitflags for stats options
pub mod options {
	#![allow(non_upper_case_globals)]

	pub const NUM_ALLOCATE: u64 = 1 << 0;
	pub const NUM_ALLOCATE_OK: u64 = 1 << 1;
	pub const NUM_RESIZE: u64 = 1 << 2;
	pub const NUM_RESIZE_OK: u64 = 1 << 3;
	pub const NUM_REALLOCATE: u64 = 1 << 4;
	pub const NUM_REALLOCATE_OK: u64 = 1 << 5;
	pub const NUM_REALLOCATE_IN_PLACE: u64 = 1 << 6;
	pub const NUM_DEALLOCATE: u64 = 1 << 7;

	pub const NUM_OWNS: u64 = 1 << 8;
	pub const NUM_RESET: u64 = 1 << 9;

	pub const NUM_ALL: u64 = (1 << 10) - 1;

	pub const BYTES_USED: u64 = 1 << 10;
	pub const BYTES_ALLOCATED: u64 = 1 << 11;
	pub const BYTES_DEALLOCATED: u64 = 1 << 12;
	pub const BYTES_RESIZE: u64 = 1 << 13;
	pub const BYTES_CONTRACTED: u64 = 1 << 14;
	pub const BYTES_NOT_MOVED: u64 = 1 << 15;
	pub const BYTES_SLACK: u64 = 1 << 16;
	pub const BYTES_HIGH_TIDE: u64 = 1 << 17;

	pub const BYTES_ALL: u64 = ((1 << 20) - 1) & !NUM_ALL;
	pub const ALL: u64 = (1 << 20) - 1;

	#[doc(hidden)]
	pub const num_allocate: u64 = NUM_ALLOCATE;
	#[doc(hidden)]
	pub const num_allocate_ok: u64 = NUM_ALLOCATE_OK;
	#[doc(hidden)]
	pub const num_resize: u64 = NUM_RESIZE;
	#[doc(hidden)]
	pub const num_resize_ok: u64 = NUM_RESIZE_OK;
	#[doc(hidden)]
	pub const num_reallocate: u64 = NUM_REALLOCATE;
	#[doc(hidden)]
	pub const num_reallocate_ok: u64 = NUM_REALLOCATE_OK;
	#[doc(hidden)]
	pub const num_reallocate_in_place: u64 = NUM_REALLOCATE_IN_PLACE;
	#[doc(hidden)]
	pub const num_deallocate: u64 = NUM_DEALLOCATE;

	#[doc(hidden)]
	pub const num_owns: u64 = NUM_OWNS;
	#[doc(hidden)]
	pub const num_reset: u64 = NUM_RESET;

	#[doc(hidden)]
	pub const bytes_used: u64 = BYTES_USED;
	#[doc(hidden)]
	pub const bytes_allocated: u64 = BYTES_ALLOCATED;
	#[doc(hidden)]
	pub const bytes_deallocated: u64 = BYTES_DEALLOCATED;
	#[doc(hidden)]
	pub const bytes_resize: u64 = BYTES_RESIZE;
	#[doc(hidden)]
	pub const bytes_contracted: u64 = BYTES_CONTRACTED;
	#[doc(hidden)]
	pub const bytes_not_moved: u64 = BYTES_NOT_MOVED;
	#[doc(hidden)]
	pub const bytes_slack: u64 = BYTES_SLACK;
	#[doc(hidden)]
	pub const bytes_high_tide: u64 = BYTES_HIGH_TIDE;
}

/// Main macro to define a StatsCollector with specific tracked stats
///
/// Usage:
/// ```
/// stats_collector! {
///     pub struct MyStats<A> {
///         track num_allocate,
///         track num_deallocate,
///         track bytes_used,
///         track bytes_slack,
///         track bytes_high_tide,
///     }
/// }
/// ```
#[macro_export]
macro_rules! stats_collector {
    {
        $vis:vis shared struct $name:ident<$alloc:ident> {
           track num_all
        }
    } => {
        $crate::__stats_collector_impl!(
            $vis, $name, $alloc, shared, [
                num_allocate,
                num_allocate_ok,
                num_resize,
                num_resize_ok,
                num_reallocate,
                num_reallocate_ok,
                num_reallocate_in_place,
                num_deallocate,
                num_owns,
                num_reset
            ]
        );
    };
    {
        $vis:vis struct $name:ident<$alloc:ident> {
           track num_all
        }
    } => {
        $crate::__stats_collector_impl!(
            $vis, $name, $alloc, local, [
                num_allocate,
                num_allocate_ok,
                num_resize,
                num_resize_ok,
                num_reallocate,
                num_reallocate_ok,
                num_reallocate_in_place,
                num_deallocate,
                num_owns,
                num_reset
            ]
        );
    };

    // Track all bytes version - shared
    {
        $vis:vis shared struct $name:ident<$alloc:ident> {
           track bytes_all
        }
    } => {
        $crate::__stats_collector_impl!(
            $vis, $name, $alloc, shared, [
                bytes_used,
                bytes_allocated,
                bytes_deallocated,
                bytes_expanded,
                bytes_contracted,
                bytes_moved,
                bytes_not_moved,
                bytes_slack,
                bytes_high_tide
            ]
        );
    };
    // Track all bytes version
    {
        $vis:vis struct $name:ident<$alloc:ident> {
           track bytes_all
        }
    } => {
        $crate::__stats_collector_impl!(
            $vis, $name, $alloc, local, [
                bytes_used,
                bytes_allocated,
                bytes_deallocated,
                bytes_expanded,
                bytes_contracted,
                bytes_moved,
                bytes_not_moved,
                bytes_slack,
                bytes_high_tide
            ]
        );
    };

    // All stats version - shared
    {
        $vis:vis shared struct $name:ident<$alloc:ident> {
           track all
        }
    } => {
        $crate::__stats_collector_impl!(
            $vis, $name, $alloc, shared, [
                num_allocate,
                num_allocate_ok,
                num_resize,
                num_resize_ok,
                num_reallocate,
                num_reallocate_ok,
                num_reallocate_in_place,
                num_deallocate,
                num_owns,
                num_reset,
                bytes_used,
                bytes_allocated,
                bytes_deallocated,
                bytes_expanded,
                bytes_contracted,
                bytes_moved,
                bytes_not_moved,
                bytes_slack,
                bytes_high_tide
            ]
        );
    };
    // All stats version
    {
        $vis:vis struct $name:ident<$alloc:ident> {
           track all
        }
    } => {
        $crate::__stats_collector_impl!(
            $vis, $name, $alloc, local, [
                num_allocate,
                num_allocate_ok,
                num_resize,
                num_resize_ok,
                num_reallocate,
                num_reallocate_ok,
                num_reallocate_in_place,
                num_deallocate,
                num_owns,
                num_reset,
                bytes_used,
                bytes_allocated,
                bytes_deallocated,
                bytes_expanded,
                bytes_contracted,
                bytes_moved,
                bytes_not_moved,
                bytes_slack,
                bytes_high_tide
            ]
        );
    };

    // Shared (thread-safe) version
    {
        $vis:vis shared struct $name:ident<$alloc:ident> {
            $(track $field:ident),* $(,)?
        }
    } => {
        $crate::__stats_collector_impl!(
            $vis, $name, $alloc, shared, [$($field),*]
        );
    };
    // Local (non-thread-safe) version
    {
        $vis:vis struct $name:ident<$alloc:ident> {
            $(track $field:ident),* $(,)?
        }
    } => {
        $crate::__stats_collector_impl!(
            $vis, $name, $alloc, local, [$($field),*]
        );
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! __stats_collector_impl {
    ($vis:vis, $name:ident, $alloc:ident, $mode:ident, [$($field:ident),*]) => {
        // Validate all fields first
        $(
            $crate::__validate_stats_field!($field);
        )*

        // Define the struct with only the specified fields
        $vis struct $name<$alloc> {
            inner: $alloc,
            $(
                $field: $crate::__field_type!($mode u64),
            )*
        }

        impl<$alloc: Default> Default for $name<$alloc> {
            fn default() -> Self {
                Self {
                    inner: $alloc::default(),
                    $(
                        $field: <$crate::__field_type!($mode u64)>::new(0),
                    )*
                }
            }
        }

        impl<$alloc> $name<$alloc> {
            pub const fn new(inner: $alloc) -> Self {
                Self {
                    inner,
                    $(
                        $field: <$crate::__field_type!($mode u64)>::new(0),
                    )*
                }
            }

            #[inline]
            #[allow(dead_code)]
            pub fn inner(&self) -> &$alloc {
                &self.inner
            }

            #[inline]
            #[allow(dead_code)]
            pub fn inner_mut(&mut self) -> &mut $alloc {
                &mut self.inner
            }

            #[inline]
            #[allow(dead_code)]
            pub fn into_inner(self) -> $alloc {
                self.inner
            }

            $crate::__impl_empty!($mode $($field),*);

            $crate::__define_accessors!($mode u64, $($field),*);

        }

        impl<$alloc: core::fmt::Debug> core::fmt::Debug for $name<$alloc> {
            fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
                f.debug_struct(stringify!($name))
                    .field("inner", &self.inner)
                    $(
                        .field(stringify!($field), &$crate::__load!($mode self.$field))
                    )*
                    .finish()
            }
        }

        impl<$alloc> core::fmt::Display for $name<$alloc> {
            fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
                $(
                    writeln!(f, "{}: {}", stringify!($field), &$crate::__load!($mode self.$field))?;
                )*
                Ok(())
            }
        }

        // Implement Allocator trait
        unsafe impl<$alloc: $crate::Allocator> $crate::Allocator for $name<$alloc> {
            fn allocate(&self, layout: ::core::alloc::Layout) -> Result<::core::ptr::NonNull<[u8]>, saga_core::alloc::AllocError> {
                $crate::__impl_allocate!($mode self.allocate(layout), $($field),*)
            }

            fn allocate_zeroed(&self, layout: ::core::alloc::Layout) -> Result<::core::ptr::NonNull<[u8]>, saga_core::alloc::AllocError> {
                $crate::__impl_allocate!($mode self.allocate_zeroed(layout), $($field),*)
            }

            unsafe fn deallocate(&self, ptr: ::core::ptr::NonNull<u8>, layout: ::core::alloc::Layout) {
                $crate::__impl_deallocate!($mode self.deallocate(ptr, layout); $($field),*)
            }

            unsafe fn reallocate(
                &self,
                ptr: ::core::ptr::NonNull<u8>,
                old_layout: ::core::alloc::Layout,
                new_layout: ::core::alloc::Layout
            ) -> Result<::core::ptr::NonNull<[u8]>, saga_core::alloc::AllocError> {
                $crate::__impl_reallocate!($mode self.reallocate(ptr, old_layout, new_layout) ,$($field),*)
            }

            unsafe fn reallocate_zeroed(
                &self,
                ptr: ::core::ptr::NonNull<u8>,
                old_layout: ::core::alloc::Layout,
                new_layout: ::core::alloc::Layout
            ) -> Result<::core::ptr::NonNull<[u8]>, saga_core::alloc::AllocError> {
                $crate::__impl_reallocate!($mode self.reallocate_zeroed(ptr, old_layout, new_layout), $($field),*)
            }

            unsafe fn resize(
                &self,
                ptr: ::core::ptr::NonNull<u8>,
                layout: ::core::alloc::Layout,
                new_size: ::core::num::NonZero<usize>,
            ) -> Result<(), saga_core::alloc::AllocError> {
                $crate::__impl_resize!($mode self.resize(ptr, layout, new_size), $($field),*)
            }

            unsafe fn resize_zeroed(
                &self,
                ptr: ::core::ptr::NonNull<u8>,
                layout: ::core::alloc::Layout,
                new_size: ::core::num::NonZero<usize>,
            ) -> Result<(), saga_core::alloc::AllocError> {
                $crate::__impl_resize!($mode self.resize_zeroed(ptr, layout, new_size), $($field),*)
            }
        }

        // Implement Owns trait
        $crate::__impl_owns!($mode $name<$alloc>; $($field),*);

        // Implement Resettable trait
        $crate::__impl_reset!($mode $name<$alloc>; $($field),*);

        // Implement Usage trait
        $crate::__impl_usage!($mode $name<$alloc>; $($field),*);
    }
}

/// Helper macro to validate field names before processing
#[doc(hidden)]
#[macro_export]
macro_rules! __validate_stats_field {
	// Valid counter fields
	(num_allocate) => {};
	(num_allocate_ok) => {};
	(num_resize) => {};
	(num_resize_ok) => {};
	(num_reallocate) => {};
	(num_reallocate_ok) => {};
	(num_reallocate_in_place) => {};
	(num_deallocate) => {};

	(num_owns) => {};
	(num_reset) => {};

	// Valid byte tracking fields
	(bytes_used) => {};

	(bytes_allocated) => {};
	(bytes_deallocated) => {};
	(bytes_expanded) => {};
	(bytes_contracted) => {};

	(bytes_moved) => {};
	(bytes_not_moved) => {};
	(bytes_slack) => {};
	(bytes_high_tide) => {};

	// Common typos with suggestions
	(num_alloc) => {
		compile_error!("Unknown field 'num_alloc'. Did you mean 'num_allocate'?")
	};
	(bytes_alloc) => {
		compile_error!("Unknown field 'bytes_alloc'. Did you mean 'bytes_allocated'?")
	};
	(num_dealloc) => {
		compile_error!("Unknown field 'num_dealloc'. Did you mean 'num_deallocate'?")
	};
	(high_tide) => {
		compile_error!("Unknown field 'high_tide'. Did you mean 'bytes_high_tide'?")
	};
	(highwater) => {
		compile_error!("Unknown field 'highwater'. Did you mean 'bytes_high_tide'?")
	};
	(highwater_mark) => {
		compile_error!("Unknown field 'highwater_mark'. Did you mean 'bytes_high_tide'?")
	};
	(highwatermark) => {
		compile_error!("Unknown field 'highwatermark'. Did you mean 'bytes_high_tide'?")
	};
	(peak_size) => {
		compile_error!("Unknown field 'peak_size'. Did you mean 'bytes_high_tide'?")
	};

	// Error case with helpful message
	($field:ident) => {
		compile_error!(concat!(
			"Unknown stats field: '",
			stringify!($field),
			"'.\n\n",
			"Valid counter fields (track call counts):\n",
			"  • num_allocate               - Number of allocate() calls\n",
			"  • num_allocate_ok            - Number of successful allocations\n",
			"  • num_resize                 - Number of resize() calls\n",
			"  • num_resize_ok              - Number of successful resizes\n",
			"  • num_reallocate             - Number of reallocate() calls\n",
			"  • num_reallocate_ok          - Number of successful reallocations\n",
			"  • num_reallocate_in_place    - Number of in-place reallocations\n",
			"  • num_deallocate             - Number of deallocate() calls\n",
			"  • num_owns                   - Number of owns() calls\n",
			"  • num_reset                  - Number of reset() calls\n",
			"Valid byte tracking fields:\n",
			"  • bytes_used                 - Current bytes in use (signed, goes up/down)\n",
			"  • bytes_allocated            - Cumulative bytes allocated\n",
			"  • bytes_deallocated          - Cumulative bytes deallocated\n",
			"  • bytes_expanded             - Cumulative bytes from expansions\n",
			"  • bytes_contracted           - Cumulative bytes from contractions\n",
			"  • bytes_moved                - Bytes moved during reallocations\n",
			"  • bytes_not_moved            - Bytes in successful in-place reallocations\n",
			"  • bytes_slack                - Current internal fragmentation (signed)\n",
			"  • bytes_high_tide            - Maximum bytes ever allocated\n"
		))
	};
}

/// Declarative field type mapping - simpler than before
#[doc(hidden)]
#[macro_export]
macro_rules! __field_type {
    (shared $field:ident: $ty:ty) => {
        $field: saga_sync::atomic::Atomic<$ty>
    };
    // Local mode uses Cell
    (local $field:ident: $ty:ty) => {
        $field: ::core::cell::Cell<$ty>
    };

    // Shared mode uses atomics
    (shared $ty:ty) => {
        saga_sync::atomic::Atomic<$ty>
    };
    // Local mode uses Cell
    (local $ty:ty) => {
        ::core::cell::Cell<$ty>
    };
}

// region: Allocator method implementations

#[doc(hidden)]
#[macro_export]
macro_rules! __impl_allocate {
    ($mode:ident $self:ident.$method:ident($layout:expr), $($field:ident),*) => {{
        let result = $self.inner.$method($layout);

        $crate::__inc_if_exists!($mode $self.num_allocate; $($field),*);
        $crate::__add_if_exists!($mode $self.bytes_allocated, $layout.size() as i64; $($field),*);

        if let Ok(ptr) = result {
            let slack = (ptr.len() - $layout.size()) as i64; // Placeholder for actual slack calculation

            $crate::__inc_if_exists!($mode $self.num_allocate_ok; $($field),*);
            $crate::__add_if_exists!($mode $self.bytes_slack, slack; $($field),*);
            $crate::__add_if_exists!($mode $self.bytes_used, ptr.len() as i64; $($field),*);
            $crate::__update_high_tide!($mode $self => $($field),*);
        }


        result
    }};
}

#[doc(hidden)]
#[macro_export]
macro_rules! __impl_deallocate {
    ($mode:ident $self:ident.deallocate($ptr:expr, $layout:expr); $($field:ident),*) => {{
        $crate::__inc_if_exists!($mode $self.num_deallocate; $($field),*);

        let size = $layout.size() as i64;

        $crate::__add_if_exists!($mode $self.bytes_deallocated, size; $($field),*);
        $crate::__sub_if_exists!($mode $self.bytes_used, size; $($field),*);
        $crate::__sub_if_exists!($mode $self.bytes_slack, 0; $($field),*); // Placeholder for actual slack calculation (good_alloc_layout(ptr, layout).size() - layout.size()) as i64;
        // $crate::__sub_if_exists!($mode $self.bytes_contracted, size; $($field),*);

        // SAFETY: Caller ensures ptr and layout are valid
        unsafe { $self.inner.deallocate($ptr, $layout) }
    }};
}

#[doc(hidden)]
#[macro_export]
macro_rules! __impl_reallocate {
    ($mode:ident $self:ident.$method:ident($ptr:expr, $old_layout:expr, $new_layout:expr), $($field:ident),*) => {{
        $crate::__inc_if_exists!($mode $self.num_reallocate; $($field),*);

        let result = unsafe { $self.inner.$method($ptr, $old_layout, $new_layout) };

        if let Ok(new_ptr) = result {
            use $crate::allocator::ResizeOp;

            $crate::__inc_if_exists!($mode $self.num_reallocate_ok; $($field),*);

            let old_size = $old_layout.size();
            let new_size = $new_layout.size();

            // let slack_before = good_alloc_layout($old_layout).size() - $old_layout.size();
            // let slack = (good_alloc_layout($new_layout).size() - $new_layout.size() - slack_before) as i64; // Placeholder for actual slack calculation

            match ResizeOp::new(old_size, new_size) {
                Some(ResizeOp::Grow) => {
                    let delta = (new_size - old_size) as i64;
                    $crate::__add_if_exists!($mode $self.bytes_expanded, delta; $($field),*);
                    $crate::__add_if_exists!($mode $self.bytes_used, delta; $($field),*);
                    $crate::__update_high_tide!($mode $self => $($field),*);
                }
                Some(ResizeOp::Shrink) => {
                    let delta = (old_size - new_size) as i64;
                    $crate::__add_if_exists!($mode $self.bytes_contracted, delta; $($field),*);
                    $crate::__sub_if_exists!($mode $self.bytes_used, delta; $($field),*);
                }
                // else: same size, no stats change
                None => {}
            }
        }

        result
    }};
}

#[doc(hidden)]
#[macro_export]
macro_rules! __impl_resize {
    ($mode:ident $self:ident.$method:ident($ptr:expr, $layout:expr, $new_size:expr), $($field:ident),*) => {{
        $crate::__inc_if_exists!($mode $self.num_resize; $($field),*);

        // SAFETY: Caller ensures ptr and layout are valid
        let result = unsafe { $self.inner.resize($ptr, $layout, $new_size) };

        if result.is_ok() {
            use $crate::allocator::ResizeOp;

            $crate::__inc_if_exists!($mode $self.num_resize_ok; $($field),*);

            let old_size = $layout.size();
            let new_size = $new_size.get();

            match ResizeOp::new($layout.size(), new_size) {
                None => {}
                Some(ResizeOp::Grow) => {
                    // Growing
                    let delta = (new_size - old_size) as i64;
                    $crate::__add_if_exists!($mode $self.bytes_expanded, delta; $($field),*);
                    $crate::__add_if_exists!($mode $self.bytes_used, delta; $($field),*);
                    $crate::__update_high_tide!($mode $self => $($field),*);
                }
                Some(ResizeOp::Shrink) => {
                    // Shrinking
                    let delta = (old_size - new_size) as i64;
                    $crate::__add_if_exists!($mode $self.bytes_contracted, delta; $($field),*);
                    $crate::__sub_if_exists!($mode $self.bytes_used, delta; $($field),*);
                }
            }
        }

        result
    }};
}

// endregion: Allocator method implementations

/// Internal macro - implement Owns if needed
#[doc(hidden)]
#[macro_export]
macro_rules! __impl_owns {
    ($mode:ident $name:ty; $($field:ident),*) => {
        impl<A: $crate::allocator::Owning> $crate::allocator::Owning for $name {
            fn owns(&self, ptr: ::core::ptr::NonNull<u8>, layout: ::core::alloc::Layout) -> bool {
                $crate::__inc_if_exists!($mode self.num_owns; $($field),*);
                self.inner.owns(ptr, layout)
            }
        }
    };
}

/// Internal macro - implement Reset if needed
#[doc(hidden)]
#[macro_export]
macro_rules! __impl_reset {
    ($mode:ident $name:ty; $($field:ident),*) => {
        impl<A: $crate::allocator::Resettable> $crate::allocator::Resettable for $name {
            fn reset(&mut self, hint: $crate::allocator::ResetHint) -> Result<(), $crate::allocator::Unsupported> {
                $crate::__inc_if_exists!($mode self.num_reset; $($field),*);
                $crate::__set_if_exists!($mode self.bytes_used, 0; $($field),*);
                self.inner.reset(hint)
            }

            unsafe fn reset_unchecked(&self, hint: $crate::allocator::ResetHint) -> Result<(), $crate::allocator::Unsupported> {
                $crate::__inc_if_exists!($mode self.num_reset; $($field),*);
                $crate::__set_if_exists!($mode self.bytes_used, 0; $($field),*);
                unsafe { self.inner.reset_unchecked(hint) }
            }
        }
    };
}

/// Internal macro - Generate Usage implementation if needed
#[doc(hidden)]
#[macro_export]
macro_rules! __impl_usage {
	($mode:ident $name:ty; $($field:ident),*) => {
		// impl<A: $crate::Usage> $crate::allocator::Usage for $name {

		// }
	};
}

#[doc(hidden)]
#[macro_export]
macro_rules! __impl_managed {
	($mode:ident $name:ty; $($field:ident),*) => {
		impl<A: $crate::Managed> $crate::allocator::Managed for $name {}
	};
}

/// Generate empty() method if bytes_used is tracked
#[doc(hidden)]
#[macro_export]
macro_rules! __impl_empty {
    ($mode:ident $($field:ident),*) => {
        $crate::__gen_empty_check!($mode [bytes_used]; $($field),*);
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! __gen_empty_check {
    ($mode:ident [bytes_used]; bytes_used $(, $rest:ident)*) => {
        /// Returns true if bytesUsed is zero (only if tracking bytesUsed)
        #[inline]
        #[allow(dead_code)]
        pub fn empty(&self) -> bool {
            $crate::__load!($mode self.bytes_used) == 0
        }
    };
    ($mode:ident [$target:ident]; $other:ident $(, $rest:ident)*) => {
        $crate::__gen_empty_check!($mode [$target]; $($rest),*);
    };
    ($mode:ident [$target:ident];) => {
        // Target not found, don't generate method
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! __define {
    (local $ty:ty, $($field:ident),*) => {
        $(
            $field: Cell<$ty>,
        )*
    };
    (shared $ty:ty, $($field:ident),*) => {
        $(
            $field: Atomic<$ty>,
        )*
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! __define_accessors {
    ($mode:ident $ty:ty, $($field:ident),*) => {
        $(
            #[inline]
            #[allow(dead_code)]
            pub fn $field(&self) -> $ty {
                $crate::__load!($mode self.$field)
            }
        )*
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! __add {
	(local $field: expr, $delta: expr) => {
		$field.set($field.get().wrapping_add_signed($delta));
	};
	(shared $field: expr, $delta: expr) => {
		$field.fetch_add($delta as _, saga_sync::atomic::Ordering::Relaxed);
	};
}

#[doc(hidden)]
#[macro_export]
macro_rules! __sub {
	(local $field: expr, $delta: expr) => {
		$field.set($field.get().wrapping_sub_signed($delta));
	};
	(shared $field: expr, $delta: expr) => {
		$field.fetch_sub($delta as _, saga_sync::atomic::Ordering::Relaxed);
	};
}

#[doc(hidden)]
#[macro_export]
macro_rules! __set {
	(local $field: expr, $value: expr) => {
		$field.set($value);
	};
	(shared $field: expr, $value: expr) => {
		$field.store($value, saga_sync::atomic::Ordering::Relaxed);
	};
}

#[doc(hidden)]
#[macro_export]
macro_rules! __load {
	(local $field:expr) => {
		$field.get()
	};
	(shared $field:expr) => {
		$field.load(saga_sync::atomic::Ordering::Relaxed)
	};
}

#[doc(hidden)]
#[macro_export]
macro_rules! __set_if_exists {
    ($mode:ident $self:ident.$field:ident, $value:expr; $($f:ident),*) => {
        $(
            $crate::__set_if_exists!(@check $self, $mode $field, $value, $f);
        )*
    };

    // Check if the two identifiers match by literal comparison
    (@check $self:expr, $mode:ident num_owns, $value:expr, num_owns) => { $crate::__set!($mode $self.num_owns, $value); };
    (@check $self:expr, $mode:ident bytes_used, $value:expr, bytes_used) => { $crate::__set!($mode $self.bytes_used, $value); };
    // No match - do nothing
    (@check $self:expr, $mode:ident $target:ident, $value:expr, $field:ident) => {};
}

/// Increment field if it exists in the tracked list
#[doc(hidden)]
#[macro_export]
macro_rules! __inc_if_exists {
    ($mode:ident $self:ident.$field:ident; $($f:ident),*) => {
        $(
            $crate::__inc_if_exists!(@check $self, $mode $field, $f);
        )*
    };

    // Check if the two identifiers match by literal comparison
    (@check $self:expr, $mode:ident num_allocate, num_allocate) => { $crate::__add!($mode $self.num_allocate, 1); };
    (@check $self:expr, $mode:ident num_allocate_ok, num_allocate_ok) => { $crate::__add!($mode $self.num_allocate_ok, 1); };
    (@check $self:expr, $mode:ident num_resize, num_resize) => { $crate::__add!($mode $self.num_resize, 1); };
    (@check $self:expr, $mode:ident num_resize_ok, num_resize_ok) => { $crate::__add!($mode $self.num_resize_ok, 1); };
    (@check $self:expr, $mode:ident num_reallocate, num_reallocate) => { $crate::__add!($mode $self.num_reallocate, 1); };
    (@check $self:expr, $mode:ident num_reallocate_ok, num_reallocate_ok) => { $crate::__add!($mode $self.num_reallocate_ok, 1); };
    (@check $self:expr, $mode:ident num_reallocate_in_place, num_reallocate_in_place) => { $crate::__add!($mode $self.num_reallocate_in_place, 1); };
    (@check $self:expr, $mode:ident num_deallocate, num_deallocate) => { $crate::__add!($mode $self.num_deallocate, 1); };

    (@check $self:expr, $mode:ident num_owns, num_owns) => { $crate::__add!($mode $self.num_owns, 1); };
    (@check $self:expr, $mode:ident num_reset, num_reset) => { $crate::__add!($mode $self.num_reset, 1); };

    (@check $self:expr, $mode:ident bytes_used, bytes_used) => { $crate::__add!($mode $self.bytes_used, 1); };

    (@check $self:expr, $mode:ident bytes_allocated, bytes_allocated) => { $crate::__add!($mode $self.bytes_allocated, 1); };
    (@check $self:expr, $mode:ident bytes_deallocated, bytes_deallocated) => { $crate::__add!($mode $self.bytes_deallocated, 1); };
    (@check $self:expr, $mode:ident bytes_expanded, bytes_expanded) => { $crate::__add!($mode $self.bytes_expanded, 1); };
    (@check $self:expr, $mode:ident bytes_contracted, bytes_contracted) => { $crate::__add!($mode $self.bytes_contracted, 1); };

    (@check $self:expr, $mode:ident bytes_moved, bytes_moved) => { $crate::__add!($mode $self.bytes_moved, 1); };
    (@check $self:expr, $mode:ident bytes_not_moved, bytes_not_moved) => { $crate::__add!($mode $self.bytes_not_moved, 1); };

    (@check $self:expr, $mode:ident bytes_slack, bytes_slack) => { $crate::__add!($mode $self.bytes_slack, 1); };
    (@check $self:expr, $mode:ident bytes_high_tide, bytes_high_tide) => { $crate::__add!($mode $self.bytes_high_tide, 1); };

    // No match - do nothing
    (@check $self:expr, $mode:ident $target:ident, $field:ident) => {};
}

/// Add value to field if it exists
#[doc(hidden)]
#[macro_export]
macro_rules! __add_if_exists {
    ($mode:ident $self:ident.$field:ident, $value:expr; $($f:ident),*) => {
        $(
            $crate::__add_if_exists!(@check $self, $mode $field, $value, $f);
        )*
    };

    // Check if the two identifiers match by literal comparison
    (@check $self:expr, $mode:ident num_allocate, $value:expr, num_allocate) => { $crate::__add!($mode $self.num_allocate, $value); };
    (@check $self:expr, $mode:ident num_allocate_ok, $value:expr, num_allocate_ok) => { $crate::__add!($mode $self.num_allocate_ok, $value); };
    (@check $self:expr, $mode:ident num_resize, $value:expr, num_resize) => { $crate::__add!($mode $self.num_resize, $value); };
    (@check $self:expr, $mode:ident num_resize_ok, $value:expr, num_resize_ok) => { $crate::__add!($mode $self.num_resize_ok, $value); };
    (@check $self:expr, $mode:ident num_reallocate, $value:expr, num_reallocate) => { $crate::__add!($mode $self.num_reallocate, $value); };
    (@check $self:expr, $mode:ident num_reallocate_ok, $value:expr, num_reallocate_ok) => { $crate::__add!($mode $self.num_reallocate_ok, $value); };
    (@check $self:expr, $mode:ident num_reallocate_in_place, $value:expr, num_reallocate_in_place) => { $crate::__add!($mode $self.num_reallocate_in_place, $value); };
    (@check $self:expr, $mode:ident num_deallocate, $value:expr, num_deallocate) => { $crate::__add!($mode $self.num_deallocate, $value); };

    (@check $self:expr, $mode:ident num_owns, $value:expr, num_owns) => { $crate::__add!($mode $self.num_owns, $value); };
    (@check $self:expr, $mode:ident num_reset, $value:expr, num_reset) => { $crate::__add!($mode $self.num_reset, $value); };

    (@check $self:expr, $mode:ident bytes_used, $value:expr, bytes_used) => { $crate::__add!($mode $self.bytes_used, $value); };

    (@check $self:expr, $mode:ident bytes_allocated, $value:expr, bytes_allocated) => { $crate::__add!($mode $self.bytes_allocated, $value); };
    (@check $self:expr, $mode:ident bytes_deallocated, $value:expr, bytes_deallocated) => { $crate::__add!($mode $self.bytes_deallocated, $value); };
    (@check $self:expr, $mode:ident bytes_expanded, $value:expr, bytes_expanded) => { $crate::__add!($mode $self.bytes_expanded, $value); };
    (@check $self:expr, $mode:ident bytes_contracted, $value:expr, bytes_contracted) => { $crate::__add!($mode $self.bytes_contracted, $value); };

    (@check $self:expr, $mode:ident bytes_moved, $value:expr, bytes_moved) => { $crate::__add!($mode $self.bytes_moved, $value); };
    (@check $self:expr, $mode:ident bytes_not_moved, $value:expr, bytes_not_moved) => { $crate::__add!($mode $self.bytes_not_moved, $value); };

    (@check $self:expr, $mode:ident bytes_slack, $value:expr, bytes_slack) => { $crate::__add!($mode $self.bytes_slack, $value); };
    (@check $self:expr, $mode:ident bytes_high_tide, $value:expr, bytes_high_tide) => { $crate::__add!($mode $self.bytes_high_tide, $value); };

    // No match - do nothing
    (@check $self:expr, $mode:ident $target:ident, $value:expr, $field:ident) => {};
}

/// Subtract value from field if it exists
#[doc(hidden)]
#[macro_export]
macro_rules! __sub_if_exists {
    ($mode:ident $self:ident.$field:ident, $value:expr; $($f:ident),*) => {
        $(
            $crate::__sub_if_exists!(@check $self, $mode $field, $value, $f);
        )*
    };

    // Check if the two identifiers match by literal comparison
    (@check $self:expr, $mode:ident num_allocate, $value:expr, num_allocate) => { $crate::__sub!($mode $self.num_allocate, $value); };
    (@check $self:expr, $mode:ident num_allocate_ok, $value:expr, num_allocate_ok) => { $crate::__sub!($mode $self.num_allocate_ok, $value); };
    (@check $self:expr, $mode:ident num_resize, $value:expr, num_resize) => { $crate::__sub!($mode $self.num_resize, $value); };
    (@check $self:expr, $mode:ident num_resize_ok, $value:expr, num_resize_ok) => { $crate::__sub!($mode $self.num_resize_ok, $value); };
    (@check $self:expr, $mode:ident num_reallocate, $value:expr, num_reallocate) => { $crate::__sub!($mode $self.num_reallocate, $value); };
    (@check $self:expr, $mode:ident num_reallocate_ok, $value:expr, num_reallocate_ok) => { $crate::__sub!($mode $self.num_reallocate_ok, $value); };
    (@check $self:expr, $mode:ident num_reallocate_in_place, $value:expr, num_reallocate_in_place) => { $crate::__sub!($mode $self.num_reallocate_in_place, $value); };
    (@check $self:expr, $mode:ident num_deallocate, $value:expr, num_deallocate) => { $crate::__sub!($mode $self.num_deallocate, $value); };

    (@check $self:expr, $mode:ident num_owns, $value:expr, num_owns) => { $crate::__sub!($mode $self.num_owns, $value); };
    (@check $self:expr, $mode:ident num_reset, $value:expr, num_reset) => { $crate::__sub!($mode $self.num_reset, $value); };

    (@check $self:expr, $mode:ident bytes_used, $value:expr, bytes_used) => { $crate::__sub!($mode $self.bytes_used, $value); };

    (@check $self:expr, $mode:ident bytes_allocated, $value:expr, bytes_allocated) => { $crate::__sub!($mode $self.bytes_allocated, $value); };
    (@check $self:expr, $mode:ident bytes_deallocated, $value:expr, bytes_deallocated) => { $crate::__sub!($mode $self.bytes_deallocated, $value); };
    (@check $self:expr, $mode:ident bytes_expanded, $value:expr, bytes_expanded) => { $crate::__sub!($mode $self.bytes_expanded, $value); };
    (@check $self:expr, $mode:ident bytes_contracted, $value:expr, bytes_contracted) => { $crate::__sub!($mode $self.bytes_contracted, $value); };

    (@check $self:expr, $mode:ident bytes_moved, $value:expr, bytes_moved) => { $crate::__sub!($mode $self.bytes_moved, $value); };
    (@check $self:expr, $mode:ident bytes_not_moved, $value:expr, bytes_not_moved) => { $crate::__sub!($mode $self.bytes_not_moved, $value); };

    (@check $self:expr, $mode:ident bytes_slack, $value:expr, bytes_slack) => { $crate::__sub!($mode $self.bytes_slack, $value); };
    (@check $self:expr, $mode:ident bytes_high_tide, $value:expr, bytes_high_tide) => { $crate::__sub!($mode $self.bytes_high_tide, $value); };

    // No match - do nothing
    (@check $self:expr, $mode:ident $target:ident, $value:expr, $field:ident) => {};
}

/// Update high tide watermark
#[macro_export]
macro_rules! __update_high_tide {
    // Entry point - check if both fields exist
    ($mode:ident $self:expr => $($field:ident),*) => {
        $crate::__update_high_tide_check_both!($self, $mode; bytes_used: false, bytes_high_tide: false; $($field),*);
    };
}

/// Check if both bytes_used and bytes_high_tide are present in the field list
#[doc(hidden)]
#[macro_export]
macro_rules! __update_high_tide_check_both {
    // Found bytes_used - mark it as true
    ($self:expr, $mode:ident; bytes_used: false, bytes_high_tide: $h:tt; bytes_used $(, $tail:ident)*) => {
        $crate::__update_high_tide_check_both!($self, $mode; bytes_used: true, bytes_high_tide: $h; $($tail),*);
    };
    // Found bytes_high_tide - mark it as true
    ($self:expr, $mode:ident; bytes_used: $u:tt, bytes_high_tide: false; bytes_high_tide $(, $tail:ident)*) => {
        $crate::__update_high_tide_check_both!($self, $mode; bytes_used: $u, bytes_high_tide: true; $($tail),*);
    };
    // Skip other fields
    ($self:expr, $mode:ident; bytes_used: $u:tt, bytes_high_tide: $h:tt; $other:ident $(, $tail:ident)*) => {
        $crate::__update_high_tide_check_both!($self, $mode; bytes_used: $u, bytes_high_tide: $h; $($tail),*);
    };
    // End of list - both found, call the update
    ($self:expr, shared; bytes_used: true, bytes_high_tide: true;) => {
        $crate::util::update_high_tide_atomic(&$self.bytes_used, &$self.bytes_high_tide);
    };
    ($self:expr, local; bytes_used: true, bytes_high_tide: true;) => {
        $crate::util::update_high_tide_local(&$self.bytes_used, &$self.bytes_high_tide);
    };
    // End of list - at least one not found, do nothing
    ($self:expr, $mode:ident; bytes_used: $u:tt, bytes_high_tide: $h:tt;) => {
        // One or both fields not tracked, do nothing
    };
}

#[cfg(test)]
mod tests {
	use ::core::alloc::Layout;

	use saga_core::alloc::{Allocator, Global};

	crate::stats_collector! {
		pub struct TrackAllStats<A> {
			track all
		}
	}

	#[test]
	fn test_track_all_stats() {
		let base_allocator = Global;
		let stats_allocator = TrackAllStats::new(base_allocator);

		let layout = Layout::from_size_align(1024, 8).unwrap();

		let ptr = stats_allocator.allocate(layout).expect("Allocation failed");
		assert_eq!(stats_allocator.num_allocate(), 1);
		assert_eq!(stats_allocator.num_allocate_ok(), 1);
		assert_eq!(stats_allocator.bytes_allocated(), 1024);
		assert_eq!(stats_allocator.bytes_used(), ptr.len() as u64);
		assert_eq!(stats_allocator.bytes_high_tide(), ptr.len() as u64);

		println!("{:#?}", stats_allocator);

		unsafe { stats_allocator.deallocate(ptr.cast(), layout) };
		assert_eq!(stats_allocator.num_deallocate(), 1);
		assert_eq!(stats_allocator.bytes_deallocated(), 1024);
		assert_eq!(stats_allocator.bytes_used(), 0);

		println!("{}", stats_allocator);
	}
}
