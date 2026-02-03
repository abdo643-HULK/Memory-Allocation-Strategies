use saga_core::{
	alloc::{Layout, LayoutError},
	fmt::Debug,
	iter::Map,
	log,
	marker::PhantomData,
	mem::{ManuallyDrop, MaybeUninit, needs_drop, offset_of},
	num::NonZero,
	ptr::NonNull,
};

use alloc::alloc::handle_alloc_error;

use saga_core::{
	alloc::{AllocError, Allocator},
	leap_unwrap,
	ptr::Unique,
	size,
	try_err,
	try_unwrap,
};

use crate::{
	EmptyAllocator,
	Global,
	Resettable,
	SizedTypeProperties,
	Vec,
	allocator::{AllocatorExt, Arena, ResetHint, policies::ExponentialGrowth},
	boxed::Box,
	call_once,
	cast_dyn,
	collections::vec_deque::VecDeque,
	once_box,
};

#[doc(alias("Operation"))]
pub trait Command<Out = ()> {
	type Context;

	fn execute(self, ctx: &mut Self::Context) -> Out;

	fn chain<C2: Command<Out, Context = Self::Context>>(self, next: C2) -> CommandChain<Self, C2>
	where
		Self: Sized,
	{
		CommandChain {
			first: self,
			second: next,
		}
	}
}

pub enum DequeueError {
	Empty,
	TypeMismatch,
}

///
/// `ACmd` is the allocator used for command storage within the command buffers created by this queue.
/// [`DX12 CommandAllocator`]:
/// 	The command allocator object corresponds to the underlying allocations in which GPU commands are stored.
/// 	The command allocator object applies to both direct command lists and bundles.
/// 	You must use a command allocator object in a DirectX 12 app.
///
/// [`DX12 CommandAllocator`]: https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nn-d3d12-id3d12commandallocator
// https://developer.apple.com/documentation/metal/mtlcommandqueue
// https://developer.apple.com/documentation/metal/mtl4commandqueue
// https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nn-d3d12-id3d12commandqueue
// https://learn.microsoft.com/en-us/windows/win32/direct3d12/design-philosophy-of-command-queues-and-command-lists
pub struct CommandQueue<Ctx, Out = (), A: Allocator = Global, ACmd: Allocator = Arena<ExponentialGrowth, A>> {
	allocator: A,
	cmd_allocator: ACmd,
	_marker: PhantomData<fn(&mut Ctx) -> Out>,
}

impl<Ctx, Out, A: Allocator, ACmd: Allocator> CommandQueue<Ctx, Out, A, ACmd> {
	#[inline(always)]
	pub const fn new(allocator: A, cmd_allocator: ACmd) -> Self {
		Self {
			allocator,
			cmd_allocator,
			_marker: PhantomData,
		}
	}

	pub fn create_buffer(&self) -> CommandBuffer<Ctx, Out, A, ACmd>
	where
		A: Clone,
		ACmd: Clone,
	{
		CommandBuffer::new_in(self.allocator.clone(), self.cmd_allocator.clone())
	}

	#[inline(always)]
	pub const fn create_with_allocators(allocator: A, cmd_allocator: ACmd) -> CommandBuffer<Ctx, Out, A, ACmd> {
		CommandBuffer::new_in(allocator, cmd_allocator)
	}

	pub fn submit(&mut self, ctx: &mut Ctx, buffers: impl IntoIterator<Item = CommandBuffer<Ctx, Out, A, ACmd>>) {
		for mut buffer in buffers {
			for cmd in buffer.finish() {
				cmd.execute(ctx);
			}
		}
	}
}

// region: CommandBucket

pub struct CommandBucket<K, Ctx, Out = (), A: Allocator = Global, ACmd: Allocator = Arena<ExponentialGrowth, A>> {
	keys: Vec<K, A>,
	buffer: CommandBuffer<Ctx, Out, A, ACmd>,
}

impl<K, Ctx, Out, A: Allocator, ACmd: Allocator> CommandBucket<K, Ctx, Out, A, ACmd> {
	pub fn new() -> Self
	where
		A: Default,
		ACmd: Default,
	{
		Self {
			keys: Vec::new_in(A::default()),
			buffer: CommandBuffer::new_in(A::default(), ACmd::default()),
		}
	}

	pub fn new_in(allocator: A, cmd_allocator: ACmd) -> Self
	where
		A: Clone,
	{
		Self {
			keys: Vec::new_in(allocator.clone()),
			buffer: CommandBuffer::new_in(allocator, cmd_allocator),
		}
	}

	pub const fn len(&self) -> usize {
		if !K::IS_TRIVIAL_ZST {
			debug_assert!(self.keys.len() == self.buffer.len());
		}

		self.buffer.len()
	}

	pub const fn is_empty(&self) -> bool { self.buffer.is_empty() }

	pub const fn allocator(&self) -> &A { self.keys.allocator() }

	#[inline(always)]
	pub const fn keys(&self) -> &[K] { self.keys.as_slice() }

	#[inline(always)]
	pub fn keys_mut(&mut self) -> &mut [K] { self.keys.as_mut_slice() }

	pub const fn commands(&self) -> &CommandBuffer<Ctx, Out, A, ACmd> { &self.buffer }

	#[doc(alias("add", "append", "push"))]
	pub fn record<C: Command<Out, Context = Ctx>>(&mut self, key: K, val: C) -> Result<(), AllocError> {
		self.record_with(key, || val)
	}

	#[doc(alias("add_with", "append_with", "push_with"))]
	pub fn record_with<C: Command<Out, Context = Ctx>>(
		&mut self,
		key: K,
		func: impl FnOnce() -> C,
	) -> Result<(), AllocError> {
		self.keys.push(key);
		// 	CommandPacket packet = commandPacket::Create<U>(auxMemorySize);
		self.buffer.try_record_with(func)

		//   // store key and pointer to the data
		//   {
		//     // TODO: add some kind of lock or atomic operation here
		//     const unsigned int current = m_current++;
		//     m_keys[current] = key;
		//     m_packets[current] = packet;
		//   }

		//   commandPacket::StoreNextCommandPacket(packet, nullptr);
		//   commandPacket::StoreBackendDispatchFunction(packet, U::DISPATCH_FUNCTION);

		//   return commandPacket::GetCommand<U>(packet);
	}

	// Submit all commands in this bucket to the world
	pub fn submit(&mut self, ctx: &mut Ctx, buffers: impl IntoIterator<Item = CommandBuffer<Ctx, Out, A, ACmd>>) {
		for buffer in self.buffer.finish() {
			buffer.execute(ctx);
		}
	}

	pub fn sort(&mut self)
	where
		K: Ord,
	{
		const { assert!(!K::IS_ZST, "Calling sort on a zero-sized type") };

		if !K::IS_TRIVIAL_ZST {
			debug_assert!(self.keys.len() == self.buffer.len());
		}

		log::trace!("CommandBucket::sort: sorting {} commands", self.keys.len());

		// Create indices and sort them by keys
		let mut indices: Vec<usize> = (0..self.keys.len()).collect();
		indices.sort_by_key(|&i| &self.keys[i]);

		for (i, swap_index) in indices.into_iter().enumerate() {
			if i == swap_index {
				continue;
			}

			self.swap(i, swap_index);
		}
	}

	pub fn swap(&mut self, a: usize, b: usize) {
		self.keys.swap(a, b);
		self.buffer.packets.swap(a, b);
	}

	pub fn clear(&mut self) {
		self.keys.clear();
		self.buffer.clear();
	}

	pub fn reset(&mut self, mode: ResetHint) -> Result<(), crate::allocator::Unsupported>
	where
		ACmd: Resettable,
	{
		self.keys.clear();
		self.buffer.reset(mode)
	}

	pub fn into_pair(self) -> (Vec<K, A>, CommandBuffer<Ctx, Out, A, ACmd>) { (self.keys, self.buffer) }

	pub fn into_buffer(self) -> CommandBuffer<Ctx, Out, A, ACmd> { self.buffer }
}

impl<K, A1: Allocator + Default, A2: Allocator + Default> Default for CommandBucket<K, A1, A2> {
	fn default() -> Self { Self::new() }
}

// endregion: CommandBucket

// region: CommandBuffer

// https://developer.apple.com/documentation/metal/mtlcommandbuffer
// https://developer.apple.com/documentation/metal/mtl4commandbuffer
// https://learn.microsoft.com/en-us/windows/win32/api/d3d12/nn-d3d12-id3d12commandlist
pub struct CommandBuffer<Ctx, Out = (), A: Allocator = Global, ACmd: Allocator = Arena<ExponentialGrowth, A>> {
	cmd_allocator: ACmd,
	packets: Vec<CommandPacket<Ctx, Out>, A>,
}

impl<Ctx, Out> CommandBuffer<Ctx, Out> {
	#[inline(always)]
	pub const fn new() -> Self { Self::new_in(Global, Arena::new(ExponentialGrowth)) }
}

impl<Ctx, Out> Default for CommandBuffer<Ctx, Out> {
	fn default() -> Self { Self::new() }
}

impl<Ctx, Out, A: Allocator, ACmd: Allocator> CommandBuffer<Ctx, Out, A, ACmd> {
	#[inline(always)]
	pub const fn new_in(allocator: A, cmd_allocator: ACmd) -> Self {
		Self {
			cmd_allocator,
			packets: Vec::new_in(allocator),
		}
	}

	#[inline(always)]
	pub const fn len(&self) -> usize { self.packets.len() }

	#[inline(always)]
	pub const fn is_empty(&self) -> bool { self.packets.is_empty() }

	#[inline(always)]
	pub const fn allocator(&self) -> &A { self.packets.allocator() }

	#[inline(always)]
	pub const fn cmd_allocator(&self) -> &ACmd { &self.cmd_allocator }

	// #[inline(always)]
	// pub const fn allocator(&self) -> &Arena<ExponentialGrowth, A> { &self.allocator }

	// #[inline(always)]
	// pub const fn offset(&self) -> usize { self.allocator.offset() }

	#[doc(alias("push", "add", "append"))]
	pub fn record(&mut self, command: impl Command<Out, Context = Ctx>) { self.record_with(|| command); }

	#[doc(alias("push_with", "add_with", "append_with"))]
	pub fn record_with<C: Command<Out, Context = Ctx>>(&mut self, func: impl FnOnce() -> C) {
		let layout = Layout::for_value(&func);
		if self.try_record_with(func).is_err() {
			handle_alloc_error(layout);
		}
	}

	#[doc(alias("try_push", "try_add", "try_append"))]
	pub fn try_record(&mut self, command: impl Command<Out, Context = Ctx>) -> Result<(), AllocError> {
		self.try_record_with(|| command)
	}

	#[doc(alias("try_push", "try_add", "try_append"))]
	pub fn try_record_with<C: Command<Out, Context = Ctx>>(
		&mut self,
		func: impl FnOnce() -> C,
	) -> Result<(), AllocError> {
		let (_, _) = self.try_allocate_with_priv(func, None)?;
		Ok(())
	}

	fn try_allocate_with_priv<C: Command<Out, Context = Ctx>>(
		&mut self,
		func: impl FnOnce() -> C,
		aux_layout: Option<Layout>,
	) -> Result<(usize, NonNull<[u8]>), AllocError> {
		// 1. Allocate space for the command
		let layout = CommandPacket::<Ctx, Out>::layout::<C>(aux_layout).map_err(|_| AllocError)?;

		let (layout, _) = (Layout::new::<C>(), 0);
		let (layout, _) = match aux_layout {
			Some(aux_layout) => layout.extend(aux_layout).map_err(|_| AllocError)?,
			None => (layout, 0),
		};

		let mut cmd = self.cmd_allocator.allocate(layout)?.cast::<C>();
		unsafe { cmd.write(func()) };
		let packet = command_packet(unsafe { cmd.as_mut() }, aux_layout);

		let aux = match aux_layout {
			Some(layout) => NonNull::slice_from_raw_parts(unsafe { packet.aux::<C>() }, layout.size()),
			None => NonNull::slice_from_raw_parts(NonNull::<u8>::dangling().cast(), 0),
		};

		// 2. Store the command packet
		self.packets.try_push(packet).map_err(|_| AllocError)?;

		Ok((self.packets.len() - 1, aux))
	}

	#[inline]
	pub fn clear(&mut self) { self.packets.clear() }

	#[inline]
	pub fn reset(&mut self, mode: ResetHint) -> Result<(), crate::allocator::Unsupported>
	where
		ACmd: Resettable,
	{
		self.packets.clear();
		self.cmd_allocator.reset(mode)
	}

	pub fn finish<'a>(&'a mut self) -> impl Iterator<Item = impl Command<Out, Context = Ctx>> + 'a {
		CommandBufferIter::<_, Out, _>::new(&mut self.packets)
	}
}

impl<Ctx, Out, A: Allocator, ACmd: Allocator> IntoIterator for CommandBuffer<Ctx, Out, A, ACmd> {
	type Item = CommandBufferItem<Ctx, Out>;
	type IntoIter = CommandBufferIntoIter<Ctx, Out, A, ACmd>;

	fn into_iter(self) -> Self::IntoIter {
		CommandBufferIntoIter {
			iter: self.packets.into_iter(),
			cmd_allocator: self.cmd_allocator,
			// buffer: ManuallyDrop::new(self),
		}
	}
}

pub struct CommandBufferIntoIter<Ctx, Out, A: Allocator = Global, ACmd: Allocator = A> {
	// buffer: ManuallyDrop<CommandBuffer<Ctx, Out, A, ACmd>>,
	iter: crate::vec::IntoIter<CommandPacket<Ctx, Out>, A>,
	cmd_allocator: ACmd,
}

impl<Ctx, Out, A: Allocator, ACmd: Allocator> Iterator for CommandBufferIntoIter<Ctx, Out, A, ACmd> {
	type Item = CommandBufferItem<Ctx, Out>;

	fn next(&mut self) -> Option<Self::Item> { self.iter.next().map(CommandBufferItem::new) }
}

impl<Ctx, Out, A: Allocator, ACmd: Allocator> Drop for CommandBufferIntoIter<Ctx, Out, A, ACmd> {
	fn drop(&mut self) {}
}

pub struct CommandBufferIter<'a, Ctx, Out, A: Allocator = Global> {
	buffer: crate::collections::vec::Drain<'a, CommandPacket<Ctx, Out>, A>,
}

impl<'a, Ctx, Out, A: Allocator> CommandBufferIter<'a, Ctx, Out, A> {
	fn new(buffer: &'a mut Vec<CommandPacket<Ctx, Out>, A>) -> Self {
		Self {
			buffer: buffer.drain(..),
		}
	}
}

impl<'a, Ctx, Out, A: Allocator> Iterator for CommandBufferIter<'a, Ctx, Out, A> {
	type Item = CommandBufferItem<Ctx, Out>;

	fn next(&mut self) -> Option<Self::Item> { self.buffer.next().map(CommandBufferItem::new) }
}

pub struct CommandBufferItem<Ctx, Out> {
	cmd: CommandPacket<Ctx, Out>,
}

impl<Ctx, Out> CommandBufferItem<Ctx, Out> {
	const fn new(cmd: CommandPacket<Ctx, Out>) -> Self { Self { cmd } }
}

impl<Ctx, Out> Command<Out> for CommandBufferItem<Ctx, Out> {
	type Context = Ctx;

	fn execute(self, ctx: &mut Self::Context) -> Out { self.cmd.execute(ctx) }
}

#[allow(unpredictable_function_pointer_comparisons)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CommandPacketVTable {
	pub execute: ExecuteFn<(), ()>,
	pub drop: Option<DropFn>,
	/// The memory layout of the command. This information enables
	/// debuggers to decode raw command memory blobs. Do not remove
	/// the field, even if it appears to be unused.
	#[allow(unused)]
	pub layout_info: &'static CommandPacketLayout,
}

impl CommandPacketVTable {
	pub const fn new<Ctx, Out>(
		execute: ExecuteFn<Ctx, Out>,
		drop: Option<DropFn>,
		layout_info: &'static CommandPacketLayout,
	) -> Self {
		Self {
			drop,
			execute: unsafe { core::mem::transmute::<ExecuteFn<Ctx, Out>, ExecuteFn<(), ()>>(execute) },
			layout_info,
		}
	}
}

type ExecuteFn<Ctx, Out> = unsafe fn(cmd: NonNull<()>, ctx: &mut Ctx) -> Out;
type DropFn = unsafe fn(cmd: NonNull<()>);

const fn command_packet<C: Command<Out>, Out>(
	command: &mut C,
	aux_layout: Option<Layout>,
) -> CommandPacket<C::Context, Out> {
	#[inline(always)]
	unsafe fn execute<C: Command<Out>, Out>(cmd: NonNull<()>, ctx: &mut C::Context) -> Out {
		unsafe { cmd.cast::<C>().read().execute(ctx) }
	}

	#[inline(always)]
	unsafe fn drop_fn<C>(cmd: NonNull<()>) { unsafe { cmd.cast::<C>().drop_in_place() } }

	// unsafe { ErasedCommand::from_cmd_ptr(NonNull::new_unchecked(command)) }

	CommandPacket::new(
		NonNull::from_mut(command).cast(),
		const {
			&CommandPacketVTable::new(
				execute::<C, Out>,
				match needs_drop::<C>() {
					true => Some(drop_fn::<C>),
					false => None,
				},
				const {
					let aux_layout = None;
					let layout = try_unwrap!(CommandPacket::<C::Context, Out>::layout::<C>(aux_layout));

					let (layout, _) = (Layout::new::<C>(), 0);
					let (layout, offset_aux) = match aux_layout {
						Some(aux_layout) => try_unwrap!(layout.extend(aux_layout)),
						None => (layout, 0),
					};

					&CommandPacketLayout { layout, offset_aux: 0 }
				},
			)
		},
	)
}

#[allow(unpredictable_function_pointer_comparisons)]
#[derive(Debug, Clone, PartialEq)]
struct CommandPacket<Ctx = (), Out = ()> {
	/// Type-erased pointer to the command data *in the arena*.
	cmd: NonNull<()>,
	execute: ExecuteFn<Ctx, Out>,
	drop: Option<DropFn>,
}

/// Hold a pointer to the actual command packet and provides safe methods to interact with it.
/// The inner command packet structure looks like this:
///   - function pointer to execute the command
///   - optional function pointer to drop the command
///   - the actual command data which is type-erased and variable-sized and is therefore at the end
#[cfg(feature = "command_AoP")]
#[repr(transparent)]
struct CommandPacket<Ctx = (), Out = ()>(NonNull<RawCommandPacket<Ctx, Out>>);

#[cfg(feature = "command_AoP")]
impl<Ctx, Out> CommandPacket<Ctx, Out> {
	// const OFFSET_NEXT_COMMAND_PACKET: usize = 0;
	const OFFSET_NEXT: usize = offset_of!(ErasedCommandInner, next);
	// const OFFSET_BACKEND_DISPATCH_FUNCTION: usize = OFFSET_NEXT_COMMAND_PACKET + size_of::<CommandPacket>();
	const OFFSET_DISPATCH: usize = offset_of!(ErasedCommandInner, dispatch);
	const OFFSET_DROP: usize = offset_of!(ErasedCommandInner, drop);
	// const OFFSET_COMMAND: usize = OFFSET_BACKEND_DISPATCH_FUNCTION + size_of::<BackendDispatchFunction>();
	const OFFSET_CMD: usize = offset_of!(ErasedCommandInner, cmd);

	// pub const fn new(cmd: NonNull<()>, vtable: &'static ErasedCommandVTable) -> Self { Self { data: cmd.cast() } }

	pub const fn layout<C>(aux: Option<Layout>) -> Result<Layout, LayoutError> {
		let layout_dispatch = Layout::new::<ExecuteFn>();
		let layout_drop = Layout::new::<Option<DropFn>>();
		let layout_cmd = Layout::new::<C>();

		let (layout, _) = (layout_dispatch, 0);
		let (layout, _) = try_err!(layout.extend(layout_drop));
		let (layout, _) = try_err!(layout.extend(layout_cmd));
		let (layout, _) = match aux {
			Some(aux_layout) => try_err!(layout.extend(aux_layout)),
			None => (layout, 0),
		};

		Ok(layout)
	}

	pub const unsafe fn from_cmd_ptr<C>(cmd: NonNull<C>) -> Self { Self(unsafe { cmd.sub(Self::OFFSET_CMD).cast() }) }

	pub const unsafe fn execute_fn_from_cmd_ptr<C: Command<(), Context = Ctx>>(cmd: NonNull<C>) -> ExecuteFn {
		// unsafe {
		// 	cmd.cast::<u8>()
		// 		.sub(Self::OFFSET_CMD)
		// 		.add(Self::OFFSET_DISPATCH)
		// 		.cast::<DispatchFn>()
		// 		.read()
		// }

		unsafe { Self::inner_from_ptr(cmd) }.execute
	}

	pub const unsafe fn next_from_cmd_ptr<'a, C: Command<(), Context = Ctx>>(
		cmd: NonNull<C>,
	) -> Option<&'a CommandPacket<C::Context>> {
		// unsafe {
		// 	cmd.cast::<u8>()
		// 		.sub(Self::OFFSET_CMD)
		// 		.add(Self::OFFSET_NEXT)
		// 		.cast::<NextCommand>()
		// 		.as_ref()
		// 		.as_ref()
		// }

		unsafe { Self::inner_from_ptr(cmd) }.next.as_ref()
	}

	pub const unsafe fn aux<C>(&self) -> NonNull<u8> { unsafe { self.0.as_ref().cmd.byte_add(size_of::<C>()).cast() } }

	pub fn execute(mut self, ctx: &mut Ctx) -> Out {
		let execute = unsafe { self.0.as_ref().execute };
		let command = unsafe { self.0.as_ref().cmd };
		let mut out = MaybeUninit::<Out>::uninit();
		unsafe {
			execute(
				command,
				NonNull::new_unchecked(ctx).cast(),
				NonNull::new_unchecked(&mut out).cast(),
			)
		};
		unsafe { out.assume_init() }
	}

	const unsafe fn inner_from_ptr<'a, C: Command<(), Context = Ctx>>(
		cmd: NonNull<C>,
	) -> &'a RawCommandPacket<C::Context> {
		unsafe { cmd.byte_sub(Self::OFFSET_CMD).cast::<RawCommandPacket<C::Context>>().as_ref() }
	}
}

impl<Ctx, Out> CommandPacket<Ctx, Out> {
	const OFFSET_EXECUTE: usize = offset_of!(RawCommandPacket, execute);
	const OFFSET_DROP: usize = offset_of!(RawCommandPacket, drop);
	const OFFSET_CMD: usize = offset_of!(RawCommandPacket, cmd);

	pub const fn layout<C>(aux: Option<Layout>) -> Result<Layout, LayoutError> {
		let layout_dispatch = Layout::new::<ExecuteFn<Ctx, Out>>();
		let layout_drop = Layout::new::<Option<DropFn>>();
		let layout_cmd = Layout::new::<C>();

		let (layout, _) = (layout_dispatch, 0);
		let (layout, _) = try_err!(layout.extend(layout_drop));
		let (layout, _) = try_err!(layout.extend(layout_cmd));
		let (layout, _) = match aux {
			Some(aux_layout) => try_err!(layout.extend(aux_layout)),
			None => (layout, 0),
		};

		Ok(layout)
	}

	pub const fn new(cmd: NonNull<()>, vtable: &'static CommandPacketVTable) -> Self {
		Self {
			cmd,
			execute: unsafe { core::mem::transmute::<ExecuteFn<(), ()>, ExecuteFn<Ctx, Out>>(vtable.execute) },
			drop: vtable.drop,
		}
	}

	pub const unsafe fn aux<C>(&self) -> NonNull<u8> { unsafe { self.cmd.byte_add(size_of::<C>()).cast() } }

	pub const fn execute_fn(&self) -> ExecuteFn<Ctx, Out> { self.execute }

	pub fn execute(self, ctx: &mut Ctx) -> Out { unsafe { (self.execute)(self.cmd, ctx) } }
}

impl<Ctx, Out> Drop for CommandPacket<Ctx, Out> {
	#[cfg(feature = "command_AoP")]
	fn drop(&mut self) {
		// let vtable = self.vtable;
		// let vtable = unsafe { self.command.byte_add(Self::OFFSET_DISPATCH).cast::<ErasedCommandVTable>().as_ref() };
		let vtable = unsafe { self.cmd.as_ref() };
		if let Some(drop_fn) = vtable.drop {
			unsafe { drop_fn(self.cmd.cast()) };
		}
	}

	#[inline(always)]
	fn drop(&mut self) {
		if let Some(drop_fn) = self.drop {
			unsafe { drop_fn(self.cmd.cast()) };
		}
	}
}

/// Memory layout of a CommandPacket.
///
/// This struct contains the following information:
///
/// 1. How to allocate and deallocate the task.
/// 2. How to access the fields inside the task.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CommandPacketLayout {
	layout: Layout,
	// offset_drop: usize,
	// offset_cmd: usize,
	offset_aux: usize,
}

// Stores a command alongside its metadata.
// `repr(C)` prevents the compiler from reordering the fields,
#[repr(C)]
struct RawCommandPacket<Ctx = (), Out = ()> {
	execute: ExecuteFn<Ctx, Out>,
	drop: Option<DropFn>,
	cmd: NonNull<()>, // Unsized command data
	_marker: PhantomData<fn(&mut Ctx) -> Out>,
}

// Stores a command alongside its metadata.
// `repr(C)` prevents the compiler from reordering the fields,
// while `repr(packed)` prevents the compiler from inserting padding bytes.
#[repr(C, packed)]
struct BevyPacket<C> {
	// meta: CommandMeta,
	command: C,
}

type BackendDispatchFunction = unsafe fn(*mut ());

pub const fn command_fn<Ctx, Out, F: FnOnce(&mut Ctx) -> Out>(func: F) -> CommandFn<F, Ctx> { CommandFn::new(func) }

// https://developer.apple.com/documentation/foundation/blockoperation
pub struct CommandFn<F, Ctx> {
	func: F,
	_marker: PhantomData<Ctx>,
}

impl<Ctx, Out, F: FnOnce(&mut Ctx) -> Out> CommandFn<F, Ctx> {
	pub const fn new(func: F) -> Self {
		Self {
			func,
			_marker: PhantomData,
		}
	}
}

impl<Ctx, Out, F: FnOnce(&mut Ctx) -> Out> Command<Out> for CommandFn<F, Ctx> {
	type Context = Ctx;

	fn execute(self, ctx: &mut Self::Context) -> Out { (self.func)(ctx) }
}

impl<Out, F: FnOnce() -> Out> Command<Out> for F {
	type Context = ();

	fn execute(self, ctx: &mut Self::Context) -> Out { self() }
}

// https://docs.rs/undo/latest/undo/trait.Edit.html
pub trait MergeableCommand {
	fn merge(&mut self, other: Self) -> Merged<Self>
	where
		Self: Sized,
	{
		Merged::No(other)
	}
}

// https://docs.rs/undo/latest/undo/enum.Merged.html
/// Says if the [`Edit`] command have been merged with another command.
#[derive(Copy, Clone, Debug)]
pub enum Merged<E> {
	/// The edits have been merged.
	///
	/// This means that the `other` edit will not be added to the stack.
	Yes,
	/// The edits have not been merged.
	///
	/// We need to return the `other` edit so it can be added to the stack.
	No(E),
	/// The two edits cancels each other out.
	///
	/// This means that both edits will be removed from the stack.
	Annul,
}

// https://doc.qt.io/qt-6/qundocommand.html
pub trait ReversibleCommand<Out = ()> {
	type Context;

	fn execute(&mut self, ctx: &mut Self::Context) -> Out;
	fn undo(&mut self, ctx: &mut Self::Context) -> Out;

	fn redo(&mut self, ctx: &mut Self::Context) -> Out { self.execute(ctx) }
}

// https://doc.qt.io/qt-6/qundostack.html
pub struct CommandHistory<Ctx, Out = (), A: Allocator = Global> {
	history: VecDeque<Box<dyn ReversibleCommand<Out, Context = Ctx>>, A>,
	/// The "playhead." Points to the *next* event to be redone.
	/// `log[0..cursor]` is the "Past" (Undo Stack).
	/// `log[cursor..]` is the "Future" (Redo Stack).
	cursor: usize,
	limit: Option<NonZero<usize>>,
}

impl<Ctx, Out, A: Allocator> CommandHistory<Ctx, Out, A> {
	#[inline(always)]
	pub const fn new_in(allocator: A) -> Self {
		Self {
			history: VecDeque::new_in(allocator),
			cursor: 0,
			limit: None,
		}
	}

	#[inline(always)]
	pub const fn len(&self) -> usize { self.history.len() }

	#[inline(always)]
	pub const fn is_empty(&self) -> bool { self.history.is_empty() }

	#[inline(always)]
	pub const fn limit(&self) -> Option<NonZero<usize>> { self.limit }

	#[inline(always)]
	pub fn set_limit(&mut self, limit: Option<NonZero<usize>>) { self.limit = limit; }

	#[inline(always)]
	pub const fn cursor(&self) -> usize { self.cursor }

	#[inline(always)]
	pub const fn can_undo(&self) -> bool { self.cursor > 0 }

	#[inline(always)]
	pub const fn can_redo(&self) -> bool { self.cursor < self.history.len() }

	#[inline(always)]
	pub const fn undo_count(&self) -> usize { self.cursor }

	#[inline(always)]
	pub const fn redo_count(&self) -> usize { self.history.len() - self.cursor }

	pub fn undo_stack(&self) -> &[Box<dyn ReversibleCommand<Out, Context = Ctx>>] {
		// &self.history[..self.cursor]
		self.history.as_slices().0
	}

	pub fn redo_stack(&self) -> &[Box<dyn ReversibleCommand<Out, Context = Ctx>>] {
		// &self.history[self.cursor..]
		self.history.as_slices().1
	}

	pub fn undo(&mut self, ctx: &mut Ctx) {
		if self.can_undo() {
			// self.cursor -= 1;
			// self.history[self.cursor].undo(ctx);
		}
	}

	pub fn redo(&mut self, ctx: &mut Ctx) {
		if self.cursor < self.history.len() {
			self.history[self.cursor].redo(ctx);
			self.cursor += 1;
		}
	}

	pub fn execute(&mut self, ctx: &mut Ctx, mut cmd: impl ReversibleCommand<Out, Context = Ctx> + 'static) -> Out {
		// If the cursor is not at the end, any new event invalidates the old "future."
		match self.limit {
			Some(limit) if self.history.len() >= limit.get() => {
				self.history.pop_front();
				// if self.cursor > 0 {
				// 	self.cursor -= 1;
				// }
			},
			_ => {},
		}

		// Execute the new command.
		let out = cmd.execute(ctx);

		self.clear_redo();

		// Store the command.
		self.history.push_back(cast_dyn!(Box::new_in(cmd, Global)));
		// Move the cursor to the new end of the timeline.
		self.cursor = self.history.len();

		out
	}

	/// Helper to drop all commands in the "future" (redo stack).
	pub fn clear_redo(&mut self) { self.history.truncate(self.cursor); }
}

pub trait CommandExt<Out>: Command<Out> {
	fn group(self) -> CommandGroup<Self::Context, Out>
	where
		Self: Sized + 'static,
		Self::Context: 'static,
	{
		self.group_in(Default::default())
	}

	fn group_in<A: Allocator + Clone>(self, allocator: A) -> CommandGroup<Self::Context, Out, A>
	where
		Self: Sized + 'static,
		Self::Context: 'static,
	{
		let mut group = CommandGroup::new_in(allocator.clone());
		group.push(self);
		group
	}

	fn group_with_capacity(self, capacity: usize) -> CommandGroup<Self::Context, Out>
	where
		Self: Sized + 'static,
		Out: 'static,
		Self::Context: 'static,
	{
		self.group_with_capacity_in(capacity, Default::default())
	}

	fn group_with_capacity_in<A: Allocator + Clone>(
		self,
		capacity: usize,
		allocator: A,
	) -> CommandGroup<Self::Context, Out, A>
	where
		Self: Sized + 'static,
		Out: 'static,
		Self::Context: 'static,
	{
		let mut group = CommandGroup::with_capacity_in(capacity, allocator);
		group.push(self);
		group
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CommandChain<C1, C2> {
	first: C1,
	second: C2,
}

impl<Ctx, C1: Command<Context = Ctx>, C2: Command<Context = Ctx>> Command for CommandChain<C1, C2> {
	type Context = Ctx;

	fn execute(self, ctx: &mut Self::Context) {
		self.first.execute(ctx);
		self.second.execute(ctx);
	}
}

impl<Out1, Out2, Ctx, C1: Command<Out1, Context = Ctx>, C2: Command<Out2, Context = Ctx>> Command<(Out1, Out2)>
	for CommandChain<C1, C2>
{
	type Context = Ctx;

	fn execute(self, ctx: &mut Self::Context) -> (Out1, Out2) { (self.first.execute(ctx), self.second.execute(ctx)) }
}

impl<Out1, Out2, Ctx, C1: ReversibleCommand<Out1, Context = Ctx>, C2: ReversibleCommand<Out2, Context = Ctx>>
	ReversibleCommand<(Out1, Out2)> for CommandChain<C1, C2>
{
	type Context = Ctx;

	#[inline(always)]
	fn execute(&mut self, ctx: &mut Self::Context) -> (Out1, Out2) {
		(self.first.execute(ctx), self.second.execute(ctx))
	}

	#[inline(always)]
	fn undo(&mut self, ctx: &mut Self::Context) -> (Out1, Out2) {
		let (out2, out1) = (self.second.undo(ctx), self.first.undo(ctx));
		(out1, out2)
	}

	#[inline(always)]
	fn redo(&mut self, ctx: &mut Self::Context) -> (Out1, Out2) { (self.first.redo(ctx), self.second.redo(ctx)) }
}

#[derive(Debug)]
#[doc(alias("MacroCommand"))]
pub struct CommandGroup<Ctx, Out = (), A: Allocator = Global> {
	commands: Vec<DynamicCommand<Ctx, Out>, A>,
	outputs: Vec<Out, A>,
}

impl<Ctx, Out, A: Allocator> CommandGroup<Ctx, Out, A> {
	pub fn new_in(allocator: A) -> Self
	where
		A: Clone,
	{
		Self {
			commands: Vec::new_in(allocator.clone()),
			outputs: Vec::new_in(allocator),
		}
	}

	pub fn with_capacity_in(capacity: usize, allocator: A) -> Self
	where
		A: Clone,
	{
		Self {
			commands: Vec::with_capacity_in(capacity, allocator.clone()),
			outputs: Vec::with_capacity_in(capacity, allocator),
		}
	}

	pub fn push<C: Command<Out, Context = Ctx> + 'static>(&mut self, command: C) {
		self.commands.push(DynamicCommand::new(move |ctx| command.execute(ctx)));
	}
}

impl<Ctx, A: Allocator> Command for CommandGroup<Ctx, (), A> {
	type Context = Ctx;

	fn execute(mut self, ctx: &mut Self::Context) {
		for command in self.commands.drain(..) {
			command.execute(ctx)
		}
	}
}

impl<Ctx, Out, A: Allocator> Command<Vec<Out, A>> for CommandGroup<Ctx, Out, A> {
	type Context = Ctx;

	fn execute(mut self, ctx: &mut Self::Context) -> Vec<Out, A> {
		for command in self.commands.drain(..) {
			self.outputs.push(command.execute(ctx));
		}

		self.outputs
	}
}

once_box!(
	DynamicCommand<Ctx, Out>(ctx: &mut Ctx) -> Out
);

impl<Ctx, Out, A: Allocator> Debug for DynamicCommand<Ctx, Out, A> {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result { f.debug_struct("DynamicCommand").finish() }
}

impl<Ctx, Out, A: Allocator> Command<Out> for DynamicCommand<Ctx, Out, A> {
	type Context = Ctx;

	fn execute(self, ctx: &mut Self::Context) -> Out { self.call_once(ctx) }
}

pub struct ReversableCommandGroup<Ctx, A: Allocator = Global> {
	commands: Vec<Box<dyn ReversibleCommand<Context = Ctx>>, A>,
}

impl<Ctx, A: Allocator> ReversableCommandGroup<Ctx, A> {
	pub fn new_in(allocator: A) -> Self
	where
		A: Clone,
	{
		Self {
			commands: Vec::new_in(allocator),
		}
	}

	#[doc(alias("add", "append"))]
	pub fn push<C: ReversibleCommand<Context = Ctx> + 'static>(&mut self, command: C) {
		self.commands.push(cast_dyn!(Box::new_in(command, Global)));
	}
}

impl<Ctx, A: Allocator> ReversibleCommand for ReversableCommandGroup<Ctx, A> {
	type Context = Ctx;

	fn execute(&mut self, ctx: &mut Self::Context) {
		for command in self.commands.iter_mut() {
			command.execute(ctx);
		}
	}

	fn undo(&mut self, ctx: &mut Self::Context) {
		for command in self.commands.iter_mut().rev() {
			command.undo(ctx);
		}
	}

	fn redo(&mut self, ctx: &mut Self::Context) {
		for command in self.commands.iter_mut() {
			command.redo(ctx);
		}
	}
}

type ReversibleCommandAllocator = EmptyAllocator;

/// A replay buffer for debugging that uses a single log
/// and a cursor to represent the "present time."
pub struct ReplayBuffer<Ctx = (), A: Allocator = Global> {
	/// A single, linear log of all events that have happened.
	log: Vec<Box<dyn ReversibleCommand<Context = Ctx>, ReversibleCommandAllocator>, Arena<ExponentialGrowth, A>>,
	/// The "playhead." Points to the *next* event to be redone.
	/// `log[0..cursor]` is the "Past" (Undo Stack).
	/// `log[cursor..]` is the "Future" (Redo Stack).
	cursor: usize,
	arena: Arena<ExponentialGrowth, A>,
	_marker: PhantomData<Ctx>,
}

impl<Ctx, A: Allocator + Clone> ReplayBuffer<Ctx, A> {
	pub fn new_in(allocator: A) -> Self {
		Self {
			arena: Arena::new_in(ExponentialGrowth, allocator.clone()),
			log: Vec::new_in(Arena::new_in(ExponentialGrowth, allocator)),
			cursor: 0,
			_marker: PhantomData,
		}
	}
}

impl<Ctx, A: Allocator> ReplayBuffer<Ctx, A> {
	/// Records a new event that just happened in the game.
	pub fn record<C>(&mut self, ctx: &mut Ctx, mut cmd: C)
	where
		C: ReversibleCommand<Context = Ctx> + 'static,
	{
		// 1. Handle timeline divergence.
		// If the cursor is not at the end, any new event
		// invalidates the old "future."
		if self.cursor < self.log.len() {
			self.log.truncate(self.cursor);
		}

		// 2. Execute the new command.
		cmd.execute(ctx);

		// 3. Allocate and store the command.
		// let vtable = <C as AsErasedCommand>::vtable();
		// let data = self.arena.alloc(new_cmd) as *mut C as *mut u8;
		// let type_id = <C as AsErasedCommand>::type_id();

		self.log
			.push(cast_dyn!(Box::new_in(cmd, ReversibleCommandAllocator::default())));

		// 4. Move the cursor to the new end of the timeline.
		self.cursor = self.log.len();
	}

	/// Steps one event backward in the timeline.
	pub fn scrub_backward(&mut self, ctx: &mut Ctx) {
		if self.cursor > 0 {
			// 1. Move the cursor back.
			self.cursor -= 1;

			// 2. Get the command at the new cursor position and undo it.
			self.log[self.cursor].undo(ctx);
			// unsafe { (cmd.vtable.undo)(cmd.data) };
		}
	}

	/// Steps one event forward in the timeline.
	pub fn scrub_forward(&mut self, ctx: &mut Ctx) {
		if self.cursor < self.log.len() {
			// 1. Get the command at the current cursor position and execute (redo) it.
			self.log[self.cursor].redo(ctx);
			// unsafe { (cmd.vtable.execute)(cmd.data) };

			// 2. Move the cursor forward.
			self.cursor += 1;
		}
	}

	/// Jumps to the very beginning of the timeline.
	pub fn scrub_to_start(&mut self, ctx: &mut Ctx) {
		while self.cursor > 0 {
			self.scrub_backward(ctx);
		}
	}

	/// Jumps to the very end of the timeline (live state).
	pub fn scrub_to_end(&mut self, ctx: &mut Ctx) {
		while self.cursor < self.log.len() {
			self.scrub_forward(ctx);
		}
	}
}

impl<A: Allocator> Iterator for ReplayBuffer<A> {
	type Item = Box<dyn ReversibleCommand<Context = ()>>;

	fn next(&mut self) -> Option<Self::Item> { None }
}

impl<A: Allocator> DoubleEndedIterator for ReplayBuffer<A> {
	fn next_back(&mut self) -> Option<Self::Item> { None }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum OperationState {
	#[default]
	Idle,
	Executing,
	Cancelled,
	Finished,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Priority {
	VeryLow,
	Low,
	#[default]
	Normal,
	High,
	VeryHigh,
}

// https://developer.apple.com/documentation/foundation/operation
// https://developer.apple.com/documentation/foundation/blockoperation
struct Operation {
	state: OperationState,
	cancel_requested: bool,
}

impl Operation {
	pub fn start(&self) {
		// Implementation goes here
	}

	pub fn stop(&self) {
		// Implementation goes here
	}
}

// https://doc.rust-lang.org/std/thread/struct.JoinHandle.html
pub struct OperationHandle {}

impl OperationHandle {
	pub fn cancel(&self) {
		// Implementation goes here
	}

	/// Blocks the current thread until the operation has finished executing.
	pub fn wait(self) {
		// Implementation goes here
	}
}

// https://www.hardmo.de/article/2021-03-14-zst-proof-types.md#zsts-as-marker-trait-replacements
#[derive(Clone, Copy)]
struct IsCopy<T>(PhantomData<T>);

impl<T: Copy> IsCopy<T> {
	pub const PROOF: Self = Self::new();

	// The constructor is gated by T: Copy
	pub const fn new() -> Self { IsCopy(PhantomData) }
}

// But the method itself has _no_ bound.
fn some_op_that_requires_copy<T>(_: IsCopy<T>) {
	// ..
}

#[cfg(test)]
mod tests {
	use saga_core::hint::black_box;

	use super::*;

	#[test]
	fn test_command_buffer() {
		test_log::env_logger::builder().filter_level(log::LevelFilter::Trace).init();

		let mut queue = CommandQueue::new(Global, Default::default());

		let mut ctx = RenderContext {
			device: backend::Device::empty(),
		};

		pub static GBUFFER_SIZE: usize = size_of::<CommandBucket<u64, RenderContext>>();
		pub static COMMAND_BUFFER_SIZE: usize = size_of::<CommandBuffer<RenderContext>>();

		let mut gbuffer = CommandBucket::<u64, RenderContext>::new();

		log::trace!("gbuffer recording: start");

		for i in 0..40_000u32 {
			_ = gbuffer.record_with((i % 1000) as u64, || {
				command_fn(move |ctx: &mut RenderContext| {
					ctx.draw([Draw {
						vertex_count: black_box(5),
						start_vertex: black_box(i),

						vertex_layout: black_box(i % 7),
						vertex_buffer: black_box(i % 11),
						index_buffer: black_box(i % 13),
					}])
				})
			});
		}

		log::trace!("gbuffer recording: end");

		log::trace!("gbuffer sorting: start");
		log::debug!(
			"keys: {:?}",
			(
				&gbuffer.keys()[..20.min(gbuffer.len())],
				&gbuffer.keys()[gbuffer.len().saturating_sub(20)..]
			)
		);
		gbuffer.sort();
		log::debug!(
			"keys: {:?}",
			(
				&gbuffer.keys()[..20.min(gbuffer.len())],
				&gbuffer.keys()[gbuffer.len().saturating_sub(20)..]
			)
		);
		log::trace!("gbuffer sorting: end");

		let mut lighting_bucket = CommandBucket::<u64, RenderContext>::new();

		struct DirectionalLight {
			diffuse: [f32; 4],
			specular: [f32; 4],
		}

		struct PerDirectionalLightConstants {
			diffuse: [f32; 4],
			specular: [f32; 4],
		}

		log::trace!("lighting_bucket recording: start");
		let mut directional_lights: Vec<DirectionalLight> = Vec::new();
		for light in directional_lights.iter_mut() {
			let constants = PerDirectionalLightConstants {
				diffuse: light.diffuse,
				specular: light.specular,
			};

			_ = lighting_bucket.record(
				0u64,
				command_fn(move |ctx: &mut RenderContext| {
					ctx.copy([CopyConstantBufferData::new(
						0u32,
						NonNull::slice_from_raw_parts(
							unsafe { NonNull::new_unchecked((&raw const constants).cast_mut()).cast() },
							size_of::<PerDirectionalLightConstants>(),
						),
					)])
				})
				.chain(command_fn(move |ctx: &mut RenderContext| {
					ctx.draw([Draw {
						vertex_count: 3,
						start_vertex: 0,

						vertex_layout: 0u32,
						vertex_buffer: 0u32,
						index_buffer: 0u32,
					}])
				})),
			);

			// commands::CopyConstantBufferData* copyOperation = lighting_bucket.AddCommand<commands::CopyConstantBufferData>(someKey, sizeof(PerDirectionalLightConstants));

			// copyOperation->data = commandPacket::GetAuxiliaryMemory(copyOperation);
			// copyOperation->constantBuffer = directionalLightsCB;
			// memcpy(copyOperation->data, &constants, sizeof(PerDirectionalLightConstants));
			// copyOperation->size = sizeof(PerDirectionalLightConstants);

			// commands::Draw* dc = lighting_bucket.AppendCommand<commands::Draw>(copyOperation, 0u);
			// dc->vertexCount = 3u;
			// dc->startVertex = 0u;
		}
		log::trace!("lighting_bucket recording: end");

		log::trace!("drawing: start");
		let mut unordered = CommandBuffer::new();

		for i in 0..10_000 {
			unordered.record_with(|| {
				command_fn(move |ctx: &mut RenderContext| {
					ctx.draw_indexed([DrawIndexed {
						index_count: 10,
						start_index: i,
						base_vertex: 0,

						vertex_layout: (i % 5) as VertexLayoutHandle,
						vertex_buffer: (i % 7) as VertexBufferHandle,
						index_buffer: (i % 9) as IndexBufferHandle,
					}])
				})
			});
		}
		log::trace!("drawing: end");

		queue.submit(
			&mut ctx,
			[gbuffer.into_buffer(), lighting_bucket.into_buffer(), unordered],
		);
	}

	type VertexLayoutHandle = u32;
	type VertexBufferHandle = u32;
	type IndexBufferHandle = u32;
	type ConstantBufferHandle = u32;

	#[derive(Debug, Clone, Copy, PartialEq)]
	#[repr(C)]
	pub struct Draw {
		vertex_count: u32,
		start_vertex: u32,

		vertex_layout: VertexLayoutHandle,
		vertex_buffer: VertexBufferHandle,
		index_buffer: IndexBufferHandle,
	}

	#[derive(Debug, Clone, Copy, PartialEq)]
	#[repr(C)]
	pub struct DrawIndexed {
		index_count: u32,
		start_index: u32,
		base_vertex: u32,

		vertex_layout: VertexLayoutHandle,
		vertex_buffer: VertexBufferHandle,
		index_buffer: IndexBufferHandle,
	}

	#[derive(Debug, Clone, Copy, PartialEq)]
	#[repr(C)]
	pub struct CopyConstantBufferData {
		constant_buffer: ConstantBufferHandle,
		data: NonNull<u8>,
		len: usize,
	}

	impl CopyConstantBufferData {
		pub const fn new(constant_buffer: ConstantBufferHandle, data: NonNull<[u8]>) -> Self {
			Self {
				constant_buffer,
				data: data.cast(),
				len: data.len(),
			}
		}
	}

	pub struct RenderContext {
		device: backend::Device,
	}

	impl RenderContext {
		pub fn draw(&mut self, draws: impl IntoIterator<Item = Draw>) {
			for draw in draws {
				backend::draw(&self.device, draw);
			}
		}

		pub fn draw_indexed(&mut self, draws: impl IntoIterator<Item = DrawIndexed>) {
			for draw in draws {
				backend::draw_indexed(&self.device, draw);
			}
		}

		pub fn copy(&mut self, copies: impl IntoIterator<Item = CopyConstantBufferData>) {
			for copy in copies {
				backend::copy(&self.device, copy);
			}
		}
	}

	mod backend {
		use std::{hint::black_box, ptr::NonNull, time::Duration};

		use super::{CopyConstantBufferData, Draw, DrawIndexed};

		pub struct Device(NonNull<()>);

		impl Device {
			pub const fn empty() -> Self { Self(NonNull::dangling()) }
		}

		#[unsafe(no_mangle)]
		pub extern "C" fn draw(device: &Device, draw: Draw) {
			black_box({
				_ = (device, draw);
			});
			std::thread::sleep(Duration::from_secs(1));
		}

		#[unsafe(no_mangle)]
		pub extern "C" fn draw_indexed(device: &Device, draw: DrawIndexed) {
			black_box({
				_ = (device, draw);
			});
			std::thread::sleep(Duration::from_secs(1));
		}

		#[unsafe(no_mangle)]
		pub extern "C" fn copy(device: &Device, data: CopyConstantBufferData) {
			black_box({
				_ = (device, data);
			});
			std::thread::sleep(Duration::from_secs(1));
		}
	}
}
