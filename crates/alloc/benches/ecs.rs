#![allow(dead_code)]

use std::{
	any::TypeId,
	collections::HashMap,
	hash::{BuildHasher, Hash, Hasher},
	ops::{Deref, DerefMut},
	rc::Rc,
};

use saga_alloc::{
	Allocator,
	EmptyAllocator,
	Global,
	allocator::{
		Arena,
		DerefAdapter,
		policies::{ExponentialGrowth, LinearGrowth},
		pool::{PoolAllocator, TypedPoolAllocator},
	},
	boxed::Box,
	cast_dyn,
	collections::{FixedVec, Vec},
};

use self::world::ApplyCommandsSystem;

pub use self::{
	component::{Component, DynComponent},
	debug_name::DebugName,
	entity::Entity,
	system::System,
	world::World,
};

pub type Id = u32;
pub type EntityId = Id;
pub type ComponentId = TypeId;
pub type ArchetypeHash = u64;

pub mod prelude {
	pub use super::{App, Layer, Time, component::Component, entity::Entity, system::System, world::World};
}

// https://docs.unity3d.com/6000.2/Documentation/ScriptReference/Time.html
// https://docs.unity3d.com/Packages/com.unity.entities@1.0/api/Unity.Entities.SystemAPI.Time.html
#[derive(Debug, Default, Clone, Copy, PartialEq, PartialOrd)]
pub struct Time {
	pub delta: f32,
	#[doc(alias = "elapsed")]
	pub total: f64,
}

type Uuid = [u8; 16];
// type ResourceAllocator = Global;
type ResourceAllocator = Global;
type ArchetypeAllocator = DerefAdapter<Rc<Arena<LinearGrowth, Global>>>;
type ArchetypeEntityAllocator = Global;
// type ArchetypeEntityAllocator<A> = TypedPoolAllocator<Entity, A, ExponentialGrowth>;
// type ArchetypeAllocator = Global;

type TypeUuidMap<V> = HashMap<Uuid, V, NoOpHash>;
type TypeIdMap<V> = HashMap<TypeId, V, NoOpHash>;
type TypeIdSet = HashMap<TypeId, (), NoOpHash>;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Layer(u8);

impl Layer {
	const MAX: Self = Self(u8::MAX);

	#[inline]
	pub const fn new(layer: u8) -> Self { Self(layer) }

	#[inline]
	pub const fn to_bits(self) -> u8 { self.0 }
}

impl From<u8> for Layer {
	#[inline]
	fn from(value: u8) -> Self { Self::new(value) }
}

pub trait DynResource: 'static {}

impl<T: 'static> DynResource for T {}

// https://docs.rs/bevy_ecs/latest/src/bevy_ecs/storage/resource.rs.html#303-305
pub trait Resource: DynResource + Send + Sync {}

pub trait LocalResource: DynResource {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LayerCreationError;

pub struct App {
	world: World,
	// We haven’t covered them yet, but the ECS will keep an array of SystemBase*
	// that it will iterate over when we call RunSystems.
	// These are separated in layers to provide a way to order calls (for example update the game objects before rendering them).
	systems: FixedVec<Vec<system::BoxedSystem<Global>>, { Layer::MAX.to_bits() as usize + 1 }>,
}

impl App {
	pub fn new() -> Self {
		Self {
			world: World::new(),
			systems: FixedVec::from_array([const { Vec::new() }; Layer::MAX.0 as usize + 1]),
		}
	}

	pub fn layer_count(&self) -> usize { self.systems.len() }

	pub fn create_layer(&mut self) -> Result<Layer, LayerCreationError> {
		match self.systems.len() as u8 >= Layer::MAX.0 {
			true => Err(LayerCreationError),
			false => {
				let layer = self.systems.len() as u8;
				self.systems.push(Vec::new());
				Ok(Layer(layer))
			},
		}
	}

	pub fn register_system(&mut self, layer: Layer, system: impl System<Global, In = ()>) {
		self.systems[layer.0 as usize].push(cast_dyn!(Box::new_in(system, Global)));
	}

	pub fn run_systems(&mut self, layer: Layer, time: &Time) {
		<ApplyCommandsSystem as system::System<EmptyAllocator>>::run(&mut ApplyCommandsSystem, &mut self.world);

		for system in self.systems[layer.0 as usize].iter_mut() {
			system.run(&mut self.world);

			// for archetype in self.archetypes.iter() {
			// 	if is_subset(&archetype.types, system.archetype_key()) {
			// 		// this archetype has all the types required by the system
			// 		// so we can pull it's relevant data, reinterpret them as
			// 		// their correct types, and call the Func in the system
			// 		system.run(time, archetype, ());
			// 	}
			// }
		}

		self.world.tick(time);
	}
}

impl Deref for App {
	type Target = World;

	fn deref(&self) -> &Self::Target { &self.world }
}

impl DerefMut for App {
	fn deref_mut(&mut self) -> &mut Self::Target { &mut self.world }
}

fn calculate_hash(components: impl IntoIterator<Item = ComponentId>) -> u64 {
	let mut hasher = NoOpHash.build_hasher();
	components.into_iter().for_each(|ty| ty.hash(&mut hasher));
	hasher.finish()
}

pub type Archetypes = [archetype::Archetype<ArchetypeAllocator>];

pub mod world {
	use saga_core::{
		alloc::Layout,
		any::TypeId,
		cell::{Ref, RefCell, UnsafeCell},
		fmt::Debug,
		iter,
		marker::PhantomData,
		mem::{ManuallyDrop, MaybeUninit},
		num::NonZero,
		ptr::NonNull,
		slice,
	};
	use std::{
		alloc::handle_alloc_error,
		borrow::Cow,
		collections::{HashMap, hash_map},
		ptr::addr_of_mut,
		rc::Rc,
	};

	use saga_alloc::{
		AllocError,
		Allocator,
		Global,
		Resettable,
		allocator::{
			self,
			AllocatorExt,
			Arena,
			policies::{ExponentialGrowth, LinearGrowth},
		},
		boxed::Box,
		cast_dyn,
		collections::{self, CommandBuffer, FixedVec, Vec, command_queue},
	};
	use saga_core::{leap_unwrap, num::NonMax, ptr::Unique, try_unwrap};
	use log::info;

	use self::commands::EntityCommandEncoder;
	use super::{
		ArchetypeAllocator,
		ComponentId,
		LocalResource,
		NoOpHash,
		Resource,
		ResourceAllocator,
		Time,
		TypeIdSet,
		archetype::{Archetype, Column, Table},
		component::{Bundle, Component, ComponentInfo},
		entity::{Entity, EntityLocation, EntityManager},
		query::{Query, QueryBuilder, QueryData, QueryState},
		storage::RawResourceContainer,
		system::Res,
	};

	pub struct ComponentDescriptor {
		pub id: ComponentId,
		pub name: Cow<'static, str>,
		pub layout: Layout,
		pub drop: Option<unsafe fn(NonNull<()>)>,
	}

	impl ComponentDescriptor {
		pub fn new<T: 'static>() -> Self {
			Self {
				id: ComponentId::of::<T>(),
				name: Cow::Borrowed(core::any::type_name::<T>()),
				layout: Layout::new::<T>(),
				drop: core::mem::needs_drop::<T>().then_some(|ptr| unsafe { ptr.cast::<T>().drop_in_place() }),
			}
		}
	}

	type ScratchAllocator = Rc<Arena<ExponentialGrowth, Global>>;
	// TODO: Create an actual type since we need to access reset method and we can’t do that since we can't just use RefCell<Arena<...>>
	type CommandAllocator = Rc<Arena<ExponentialGrowth, Global>>;

	pub struct World {
		pub(crate) archetypes: Vec<Archetype<ArchetypeAllocator>>,
		pub(crate) entities: EntityManager,

		// Any resource is also a component, but not all components are resources.
		pub(crate) component_registry: HashMap<ComponentId, ComponentDescriptor, NoOpHash>,
		pub(crate) component_types: TypeIdSet,
		// component_types: TypeIdMap<ComponentId>,
		pub(crate) resources: HashMap<TypeId, RawResourceContainer<true>, NoOpHash>,
		pub(crate) local_resources: HashMap<TypeId, RawResourceContainer<false>, NoOpHash>,

		pub(crate) command_allocators: [CommandAllocator; 128],
		pub(crate) command_buffers: [CommandBuffer<World, (), Global, CommandAllocator>; 128],

		resource_allocator: ResourceAllocator,
		tmp_allocator: ScratchAllocator,
	}

	impl Drop for World {
		fn drop(&mut self) {
			// Clean up all components in all archetypes
			for (id, resource) in self.resources.drain() {
				let desc = self
					.component_registry
					.get(&id)
					.expect("Resource type not registered, should be impossible");

				unsafe { ManuallyDrop::new(resource).drop_unchecked(desc, &self.resource_allocator) };
			}

			for (id, resource) in self.local_resources.drain() {
				let desc = self
					.component_registry
					.get(&id)
					.expect("Resource type not registered, should be impossible");

				unsafe { ManuallyDrop::new(resource).drop_unchecked(desc, &self.resource_allocator) };
			}
		}
	}

	impl World {
		// const EMPTY_ARCHETYPE_ID: Option<NonMax<u32>> = None;
		pub const EMPTY_ARCHETYPE_ID: u32 = 0;
		pub const INVALID_ARCHETYPE_ID: u32 = u32::MAX;

		pub fn new() -> Self {
			let mut archetypes = Vec::new();
			archetypes.push(Archetype::new_in(Table::new_in(
				iter::empty(),
				ArchetypeAllocator::default(),
			)));

			let command_allocators = core::array::from_fn(|_| CommandAllocator::default());

			Self {
				archetypes,
				entities: EntityManager::new(),
				component_registry: HashMap::with_hasher(NoOpHash),
				component_types: HashMap::with_hasher(NoOpHash),
				resources: HashMap::with_hasher(NoOpHash),
				local_resources: HashMap::with_hasher(NoOpHash),

				command_buffers: core::array::from_fn(|i| CommandBuffer::new_in(Global, command_allocators[i].clone())),
				command_allocators,
				resource_allocator: ResourceAllocator::default(),
				tmp_allocator: Rc::new(Arena::new(ExponentialGrowth)),
			}
		}

		pub fn default_error_handler(&mut self) -> super::error::ErrorHandler {
			|err, ctx| {
				panic!("Error executing command for {}: {err}", ctx);
			}
		}

		pub fn is_component_registered<C: Component>(&self) -> bool {
			self.component_types.contains_key(&TypeId::of::<C>())
		}

		pub fn register_component<C: Component>(&mut self) {
			self.component_registry
				.entry(TypeId::of::<C>())
				.or_insert_with(ComponentDescriptor::new::<C>);
			self.component_types
				// .entry(C::UUID)
				.entry(TypeId::of::<C>())
				.or_default();
		}

		pub fn insert_resource<R: Resource>(&mut self, resource: R) {
			match self.component_registry.entry(TypeId::of::<R>()) {
				hash_map::Entry::Vacant(desc_entry) => {
					desc_entry.insert(ComponentDescriptor::new::<R>());
					self.component_types.insert(TypeId::of::<R>(), ());
					self.resources.insert(
						TypeId::of::<R>(),
						#[allow(clippy::needless_borrows_for_generic_args)]
						RawResourceContainer::new_in(resource, &self.resource_allocator).unwrap(),
					);
				},
				hash_map::Entry::Occupied(desc_entry) => {
					let desc = desc_entry.get();
					match self.resources.entry(TypeId::of::<R>()) {
						hash_map::Entry::Occupied(res) => {
							let mut res = ManuallyDrop::new(res.remove());
							unsafe { res.replace_unchecked(desc, resource) };
							self.resources.insert(TypeId::of::<R>(), ManuallyDrop::into_inner(res));
						},
						hash_map::Entry::Vacant(res) => {
							#[allow(clippy::needless_borrows_for_generic_args)]
							res.insert(RawResourceContainer::new_in(resource, &self.resource_allocator).unwrap());
						},
					}
				},
			}
		}

		pub fn insert_local_resource<R: LocalResource>(&mut self, resource: R) {
			match self.component_registry.entry(TypeId::of::<R>()) {
				hash_map::Entry::Vacant(desc_entry) => {
					desc_entry.insert(ComponentDescriptor::new::<R>());
					self.component_types.insert(TypeId::of::<R>(), ());
					self.local_resources.insert(
						TypeId::of::<R>(),
						#[allow(clippy::needless_borrows_for_generic_args)]
						RawResourceContainer::new_local_in(resource, &self.resource_allocator).unwrap(),
					);
				},
				hash_map::Entry::Occupied(desc_entry) => {
					let desc = desc_entry.get();
					match self.local_resources.entry(TypeId::of::<R>()) {
						hash_map::Entry::Occupied(res) => {
							let mut res = ManuallyDrop::new(res.remove());
							unsafe { res.replace_unchecked(desc, resource) };
							self.local_resources.insert(TypeId::of::<R>(), ManuallyDrop::into_inner(res));
						},
						hash_map::Entry::Vacant(res) => {
							#[allow(clippy::needless_borrows_for_generic_args)]
							res.insert(RawResourceContainer::new_local_in(resource, &self.resource_allocator).unwrap());
						},
					}
				},
			}
		}

		pub fn resource<'w, R: Resource>(&self) -> Option<Res<'w, R>> {
			self.resources.get(&TypeId::of::<R>()).map(|res| Res { value: res.get() })
		}

		pub fn resource_mut<R: Resource>(&mut self) -> Option<&mut R> {
			self.resources.get_mut(&TypeId::of::<R>()).map(|res| res.get_mut())
		}

		pub fn get<C: Component>(&self, entity: Entity) -> Option<&C> {
			let archetype_index = self.archetype_index_by_id(entity)?;
			let archetype = &self.archetypes[archetype_index];
			archetype.get_component::<C>(&self.entities, entity)
		}

		pub fn get_mut<C: Component>(&mut self, entity: Entity) -> Option<&mut C> {
			let archetype_index = self.archetype_index_by_id(entity)?;
			let archetype = &mut self.archetypes[archetype_index];
			archetype.get_component_mut::<C>(&self.entities, entity)
		}

		// pub fn resource_mut<'w, R: Resource>(&self) -> Option<ResMut<'w, R>> {
		// 	self.resources.get(&TypeId::of::<R>()).map(|r| ResMut {
		// 		value: unsafe { r.cast::<R>().as_non_null_ptr().as_mut() },
		// 	})
		// }

		pub fn local_resource<'w, R: LocalResource>(&self) -> Option<core::cell::Ref<'w, R>> {
			self.local_resources.get(&TypeId::of::<R>()).map(|r| r.borrow())
		}

		pub fn local_resource_mut<'w, R: LocalResource>(&self) -> Option<core::cell::RefMut<'w, R>> {
			self.local_resources.get(&TypeId::of::<R>()).map(|r| r.borrow_mut())
		}

		pub fn entity<'a>(&'a mut self, entity: Entity) -> EntityCommandEncoder<'a, '_, CommandAllocator> {
			let thread_id =
				unsafe { core::mem::transmute::<std::thread::ThreadId, u64>(std::thread::current().id()) } as usize - 1;
			// let allocator = &self.command_allocators[thread_id as usize];
			// TODO: actually use a safe way to get the command queue for the current thread
			// SAFETY: we know that entity commands will not outlive the world and that the commands will not access command queues from the world
			let command_buffer = unsafe { NonNull::from_mut(&mut self.command_buffers[thread_id as usize]).as_mut() };
			EntityCommandEncoder::from_entity(entity, self, command_buffer)
		}

		pub fn spawn<'a>(&'a mut self) -> EntityCommandEncoder<'a, '_, CommandAllocator> {
			let thread_id =
				unsafe { core::mem::transmute::<std::thread::ThreadId, u64>(std::thread::current().id()) } as usize - 1;
			// TODO: actually use a safe way to get the command queue for the current thread
			// SAFETY: we know that entity commands will not outlive the world and that the commands will not access command queues from the world
			let command_queue = unsafe { NonNull::from_mut(&mut self.command_buffers[thread_id as usize]).as_mut() };
			EntityCommandEncoder::new(self, command_queue)
		}

		pub fn despawn(&mut self, entity: Entity) { self.remove_entity(entity); }

		pub fn query<Q: QueryData>(&mut self) -> QueryState<Q, ()> { QueryBuilder::<Q, ()>::new(self).build() }

		pub fn tick(&mut self, time: &Time) {
			// for archetype in self.archetypes.iter_mut() {
			// 	for component in archetype.components.values_mut() {
			// 		component.tick(time);
			// 	}
			// }

			let _ = Rc::get_mut(&mut self.tmp_allocator).unwrap().reset();
		}

		fn remove_entity(&mut self, entity: Entity) {
			let Some(loc) = self.entities.remove(entity) else { return };
			if let Some(archetype_index) = loc.archetype_index {
				self.archetypes[archetype_index.get() as usize].table.swap_remove_row(loc.row);
			}
		}

		fn archetype_index_by_id(&self, entity: Entity) -> Option<usize> {
			let ptr = self.entities.get(entity)?;
			match ptr.archetype_index {
				Some(index) => Some(index.get() as usize),
				None => Some(0), // Void archetype
			}
		}
	}

	impl Default for World {
		fn default() -> Self { Self::new() }
	}

	impl Debug for World {
		fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
			f.debug_struct("World")
				.field("archetypes", &self.archetypes)
				.field("entities", &self.entities)
				.field("component_registry", &self.component_registry.keys())
				.field("component_types", &self.component_types.keys())
				.field("resources", &self.resources.keys())
				.field("local_resources", &self.local_resources.keys())
				.finish()
		}
	}

	// https://docs.rs/bevy_ecs/latest/src/bevy_ecs/world/unsafe_world_cell.rs.html
	#[derive(Copy, Clone)]
	pub struct UnsafeWorldCell<'w> {
		ptr: *mut World,
		#[cfg(debug_assertions)]
		allows_mutable_access: bool,
		_marker: PhantomData<(&'w World, &'w UnsafeCell<World>)>,
	}

	// SAFETY: `&World` and `&mut World` are both `Send`
	unsafe impl Send for UnsafeWorldCell<'_> {}
	// SAFETY: `&World` and `&mut World` are both `Sync`
	unsafe impl Sync for UnsafeWorldCell<'_> {}

	impl<'w> UnsafeWorldCell<'w> {
		pub fn readonly(world: &'w World) -> Self {
			Self {
				ptr: core::ptr::from_ref(world).cast_mut(),
				#[cfg(debug_assertions)]
				allows_mutable_access: false,
				_marker: PhantomData,
			}
		}

		pub fn mutable(world: &'w mut World) -> Self {
			Self {
				ptr: core::ptr::from_ref(world).cast_mut(),
				#[cfg(debug_assertions)]
				allows_mutable_access: true,
				_marker: PhantomData,
			}
		}

		#[cfg_attr(debug_assertions, inline(never), track_caller)]
		#[cfg_attr(not(debug_assertions), inline(always))]
		pub(crate) fn assert_allows_mutable_access(self) {
			// This annotation is needed because the
			// allows_mutable_access field doesn't exist otherwise.
			// Kinda weird, since debug_assert would never be called,
			// but CI complained in https://github.com/bevyengine/bevy/pull/17393
			#[cfg(debug_assertions)]
			debug_assert!(
				self.allows_mutable_access,
				"mutating world data via `World::as_unsafe_world_cell_readonly` is forbidden"
			);
		}

		#[inline]
		pub unsafe fn world_mut(self) -> &'w mut World {
			self.assert_allows_mutable_access();
			// SAFETY:
			// - caller ensures the created `&mut World` is the only borrow of world
			unsafe { &mut *self.ptr }
		}

		#[inline]
		pub unsafe fn world(self) -> &'w World {
			// SAFETY:
			// - caller ensures there is no `&mut World` this makes it okay to make a `&World`
			// - caller ensures there are no mutable borrows of world data, this means the caller cannot
			//   misuse the returned `&World`
			unsafe { self.unsafe_world() }
		}

		#[inline]
		unsafe fn unsafe_world(self) -> &'w World {
			// SAFETY:
			// - caller ensures that the returned `&World` is not used in a way that would conflict
			//   with any existing mutable borrows of world data
			unsafe { &*self.ptr }
		}
	}

	pub trait Command<Out = ()>: Send + 'static {
		fn apply(self, world: &mut World) -> Out;
	}

	pub struct WorldCommandAdapter<C, Out> {
		command: C,
		_marker: PhantomData<Out>,
	}

	impl<C, Out> WorldCommandAdapter<C, Out> {
		pub const fn new(command: C) -> Self {
			Self {
				command,
				_marker: PhantomData,
			}
		}
	}

	impl<Out: Send + 'static, C: Command<Out>> collections::Command<Out> for WorldCommandAdapter<C, Out> {
		type Context = World;

		fn execute(self, ctx: &mut Self::Context) -> Out { self.command.apply(ctx) }
	}

	impl<F, Out> Command<Out> for F
	where
		F: FnOnce(&mut World) -> Out + Send + 'static,
	{
		fn apply(self, world: &mut World) -> Out { self(world) }
	}

	pub struct CommandQueue<ACmd: Allocator, A: Allocator = Global> {
		buffer: command_queue::CommandBuffer<super::world::World, (), A, ACmd>,
	}

	impl<ACmd: Allocator, A: Allocator> CommandQueue<ACmd, A> {
		pub fn new_in(cmd_allocator: ACmd, allocator: A) -> Self {
			Self {
				buffer: command_queue::CommandBuffer::new_in(allocator, cmd_allocator),
			}
		}
	}

	pub struct ApplyCommandsSystem;

	impl<A: Allocator> super::System<A> for ApplyCommandsSystem {
		type In = ();

		fn archetype_key(&self) -> &[ComponentId] { &[] }

		fn run(&mut self, world: &mut super::world::World) {
			let mut command_queue = saga_alloc::collections::command_queue::CommandQueue::<World, (), _, _>::new(
				Global,
				Rc::new(Arena::new(ExponentialGrowth)),
			);

			let command_buffers = core::mem::replace(
				&mut world.command_buffers,
				core::array::from_fn(|i| CommandBuffer::new_in(Global, world.command_allocators[i].clone())),
			);

			command_queue.submit(world, command_buffers);

			// for command_queue in world.command_buffers.iter_mut() {
			// 	for command in command_queue.buffer.finish() {
			// 		command.execute(world);
			// 	}
			// }
		}
	}

	pub mod commands {
		use super::*;

		use self::entity::{AddComponent, ClearComponents, Despawn, EntityCommand, RemoveComponent};
		use super::super::error::HandleError;

		pub type CommandBuffer<ACmd> = saga_alloc::collections::CommandBuffer<World, (), Global, ACmd>;

		pub struct EntityCommandEncoder<'a, 'b, ACmd: Allocator> {
			entity: Entity,
			entities: &'a mut EntityManager,
			buffer: &'b mut CommandBuffer<ACmd>,
		}

		impl<A: Allocator> Drop for EntityCommandEncoder<'_, '_, A> {
			fn drop(&mut self) {
				// TODO: FLUSH BUFFER
			}
		}

		impl<'a, 'b, ACmd: Allocator> EntityCommandEncoder<'a, 'b, ACmd> {
			pub fn new(world: &'a mut World, buffer: &'b mut CommandBuffer<ACmd>) -> Self
			where
				'a: 'b,
			{
				let entity = world.entities.reserve();
				info!("{}: Reserved", entity);

				let empty_archetype = &mut world.archetypes[World::EMPTY_ARCHETYPE_ID as usize];
				let loc = EntityLocation::empty(empty_archetype.table.allocate(entity));
				world.entities.insert(entity, loc); // Placeholder archetype and index.
				info!("{}: Location set {:?}", entity, loc);

				Self {
					entity,
					entities: &mut world.entities,
					buffer,
				}
			}

			pub fn from_entity(entity: Entity, world: &'a mut World, buffer: &'b mut CommandBuffer<ACmd>) -> Self
			where
				'a: 'b,
			{
				Self {
					entity,
					entities: &mut world.entities,
					buffer,
				}
			}

			pub fn id(&self) -> Entity { self.entity }

			// https://docs.rs/bevy_ecs/latest/src/bevy_ecs/world/entity_ref.rs.html#2029-2066
			pub fn add<C: Component>(&mut self, component: C) -> &mut Self { self.record(AddComponent::new(component)) }

			pub fn remove<C: Component>(&mut self) -> &mut Self { self.record(RemoveComponent::new::<C>()) }

			pub fn clear(&mut self) -> &mut Self { self.record(ClearComponents) }

			// https://docs.rs/bevy_ecs/latest/src/bevy_ecs/world/entity_ref.rs.html#2560
			pub fn despawn(&mut self) -> &mut Self { self.record(Despawn) }

			pub fn commit(self) -> Entity { self.entity }

			fn record(&mut self, command: impl EntityCommand) -> &mut Self {
				let cmd = command.with_entity(self.entity).handle_error_with(|err, ctx| {
					panic!("Error executing entity command for {}: {err}", ctx);
				});
				self.buffer.record(WorldCommandAdapter::new(cmd));
				self
			}
		}

		#[derive(Debug, thiserror::Error)]
		pub enum Error {
			#[error("Entity not found in world")]
			EntityNotFound,
			#[error("Component not found on entity")]
			ComponentNotFound,
		}

		// NOTE: This is a separate trait from `EntityCommand` because "result-returning entity commands" and
		// "non-result returning entity commands" require different implementations, so they cannot be automatically
		// implemented. And this isn't the type of implementation that we want to thrust on people implementing
		// EntityCommand.
		trait CommandWithEntity<Out> {
			/// Passes in a specific entity to an [`EntityCommand`], resulting in a [`Command`] that
			/// internally runs the [`EntityCommand`] on that entity.
			fn with_entity(self, entity: Entity) -> impl Command<Out> + HandleError<Out>;
		}

		impl<C, Out> CommandWithEntity<Result<Out, Error>> for C
		where
			C: EntityCommand<Out>,
		{
			fn with_entity(self, entity: Entity) -> impl Command<Result<Out, Error>> + HandleError<Result<Out, Error>> {
				move |world: &mut World| -> Result<Out, Error> {
					match world.entities.get(entity) {
						Some(&loc) => {
							info!("{}: Found in world at {:?}", entity, loc);
							Ok(self.apply(entity, loc, world))
						},
						None => Err(Error::EntityNotFound),
					}
				}
			}
		}

		pub mod entity {
			use saga_core::num::NonMax;
			use log::info;

			use super::super::{
				super::component::ComponentInfoIter,
				Archetype,
				ArchetypeAllocator,
				Column,
				Command,
				Component,
				ComponentId,
				ComponentInfo,
				Entity,
				EntityLocation,
				Table,
				World,
			};

			pub trait EntityCommand<Out = ()>: Send + 'static {
				/// Executes this command for the given [`Entity`].
				fn apply(self, entity: Entity, loc: EntityLocation, world: &mut World) -> Out;
			}

			impl<Out, F> EntityCommand<Out> for F
			where
				F: FnOnce(Entity, EntityLocation, &mut World) -> Out + Send + 'static,
			{
				fn apply(self, entity: Entity, loc: EntityLocation, world: &mut World) -> Out {
					self(entity, loc, world)
				}
			}

			pub struct AddComponent<C> {
				info: ComponentInfo,
				component: C,
			}

			impl<C: Component> AddComponent<C> {
				pub fn new(component: C) -> Self {
					Self {
						info: C::info(),
						component,
					}
				}
			}

			impl<C: Component> EntityCommand for AddComponent<C> {
				fn apply(self, entity: Entity, loc: EntityLocation, world: &mut World) {
					_ = add(entity, loc, world, self.component);
				}
			}

			pub struct RemoveComponent {
				pub info: ComponentInfo,
			}

			impl RemoveComponent {
				pub fn new<C: Component>() -> Self { Self { info: C::info() } }
			}

			impl EntityCommand for RemoveComponent {
				fn apply(self, entity: Entity, loc: EntityLocation, world: &mut World) {
					remove(entity, loc, world, self.info)
				}
			}

			pub struct ClearComponents;

			impl EntityCommand for ClearComponents {
				fn apply(self, entity: Entity, loc: EntityLocation, world: &mut World) {
					let Some(archetype_idx) = loc.archetype_index.map(|i| i.get() as usize) else { return };

					world.archetypes[archetype_idx].remove(&mut world.entities, entity);
					world.entities.insert(
						entity,
						EntityLocation {
							archetype_index: NonMax::<u32>::new(World::EMPTY_ARCHETYPE_ID),
							row: world.archetypes[World::EMPTY_ARCHETYPE_ID as usize].table.allocate(entity),
						},
					);
				}
			}

			pub struct Despawn;

			impl EntityCommand for Despawn {
				fn apply(self, entity: Entity, _loc: EntityLocation, world: &mut World) {
					// Implementation for despawning the entity in the world
					world.remove_entity(entity);
				}
			}

			// https://docs.rs/bevy_ecs/latest/src/bevy_ecs/world/entity_ref.rs.html#2029-2066
			pub fn add<C: Component>(
				entity: Entity,
				loc: EntityLocation,
				world: &mut World,
				component: C,
			) -> Result<(), C> {
				// let mut component = MaybeUninit::new(bundle);

				// if !self.world.is_component_registered::<C>() {
				// 	panic!("Component Not Registered!");
				// }

				// info!("{}: Adding {}", entity, B::name());

				// Either new storage (if the entity moved between storage tables due to having a new
				// component) or the prior storage (if the entity already had the component and it's value
				// is merely being updated.)
				let (archetype_idx, new_archetype_idx) =
					{
						let archetype_idx = loc.archetype_index.map_or(World::EMPTY_ARCHETYPE_ID, |i| i.get()) as usize;
						let archetype = &world.archetypes[archetype_idx];

						match archetype.contains([C::type_id()]) {
							true => {
								info!("{}: Already has component {}", entity, C::name());
								(archetype_idx, archetype_idx)
							}, // No change in archetype.
							false => {
								info!("{}: Missing {}", entity, C::name());
								// Determine which archetype the entity will move to.
								let new_archetype_columns =
									ComponentInfoIter::add(archetype.table.columns.iter(), C::info());
								match world.archetypes.iter().position(|archetype| {
									archetype.all(new_archetype_columns.clone().map(|info| info.id))
								}) {
									None => {
										info!("Creating new archetype with component {:?}", C::name());
										world.archetypes.push(Archetype::new_in(Table::new_in(
											new_archetype_columns,
											ArchetypeAllocator::default(),
										)));
										(archetype_idx, world.archetypes.len() - 1)
									},
									Some(index) => {
										info!("Found existing archetype {:?} with component {:?}", index, C::name());
										(archetype_idx, index)
									},
								}
							},
						}
					};

				if archetype_idx == new_archetype_idx {
					info!(
						"{}: Replacing {} in archetype {} at row {}",
						entity,
						C::name(),
						archetype_idx,
						loc.row
					);

					// Update the value of the existing component of the entity.
					unsafe {
						drop(world.archetypes[archetype_idx].replace_component(&world.entities, entity, component)?)
					};

					info!("{}: Replaced {}", entity, C::name());

					return Ok(());
				}

				// Copy to all component values for our entity from the old archetype storage (archetype)
				// to the new one (new_archetype).
				let [
					archetype,     // archetype
					new_archetype, // current_archetype_storage
				] = unsafe { world.archetypes.get_disjoint_unchecked_mut([archetype_idx, new_archetype_idx]) };

				// Update the storage/columns for all of the existing components on the entity.
				let (new_row, swapped_entity) = unsafe { archetype.table.move_to(&mut new_archetype.table, loc.row) };
				info!(
					"{}: Copied to new archetype_idx={} at row {}",
					entity, new_archetype_idx, new_row
				);

				// Update the storage/column for the new component.
				new_archetype.set_component_row(new_row, component);
				info!(
					"{}: Set {} in archetype_idx={} at row {}",
					entity,
					C::name(),
					new_archetype_idx,
					new_row
				);

				// Remove the entity and update the swapped entity to point to its new location.
				// archetype.remove(&mut self.world.entities, self.entity);
				if let Some(swapped) = swapped_entity {
					world.entities.insert(swapped, loc);
					info!("{}: Swapped with {}", entity, swapped);
				}

				world.entities.insert(
					entity,
					EntityLocation {
						archetype_index: NonMax::<u32>::new(new_archetype_idx as u32),
						row: new_row,
					},
				);

				Ok(())
			}

			// https://docs.rs/bevy_ecs/latest/src/bevy_ecs/world/entity_ref.rs.html#2268-2292
			pub fn remove(entity: Entity, loc: EntityLocation, world: &mut World, info: ComponentInfo) {
				let (archetype_idx, new_archetype_idx) = {
					let archetype_idx = loc.archetype_index.map_or(World::EMPTY_ARCHETYPE_ID, |i| i.get()) as usize;
					let archetype = &world.archetypes[archetype_idx];

					let new_archetype_columns = ComponentInfoIter::remove(archetype.table.columns.iter(), info);

					// Determine which archetype the entity will move to.
					match world
						.archetypes
						.iter()
						.position(|a| a.all(new_archetype_columns.clone().map(|c| c.id)))
					{
						None => {
							world.archetypes.push(Archetype::new_in(Table::new_in(
								new_archetype_columns,
								ArchetypeAllocator::default(),
							)));
							(archetype_idx, world.archetypes.len() - 1)
						},
						Some(index) => (archetype_idx, index),
					}
				};

				// Copy to all component values for our entity from the old archetype storage (archetype)
				// to the new one (new_archetype).
				let [
					archetype,     // archetype
					new_archetype, // current_archetype_storage
				] = unsafe { world.archetypes.get_disjoint_unchecked_mut([archetype_idx, new_archetype_idx]) };

				let (new_row, swapped_entity) = unsafe { archetype.table.move_to(&mut new_archetype.table, loc.row) };

				if let Some(swapped) = swapped_entity {
					world.entities.insert(swapped, loc);
				}

				world.entities.insert(
					entity,
					EntityLocation {
						archetype_index: NonMax::<u32>::new(new_archetype_idx as u32),
						row: new_row,
					},
				);
			}

			pub fn clear(entity: Entity, loc: EntityLocation, world: &mut World) -> Option<EntityLocation> {
				let archetype_idx = loc.archetype_index.map_or(World::EMPTY_ARCHETYPE_ID, |i| i.get()) as usize;

				// Copy to all component values for our entity from the old archetype storage (archetype)
				// to the empty one (empty_archetype).
				let [
					archetype,       // archetype
					empty_archetype, // current_archetype_storage
				] = unsafe {
					world
						.archetypes
						.get_disjoint_unchecked_mut([archetype_idx, World::EMPTY_ARCHETYPE_ID as usize])
				};

				let (new_row, swapped_entity) = unsafe { archetype.table.move_to(&mut empty_archetype.table, loc.row) };

				if let Some(swapped) = swapped_entity {
					world.entities.insert(swapped, loc);
				}

				let new_loc = EntityLocation {
					archetype_index: NonMax::<u32>::new(World::EMPTY_ARCHETYPE_ID),
					row: new_row,
				};

				world.entities.insert(entity, new_loc);

				Some(new_loc)
			}
		}
	}

	#[cfg(test)]
	mod tests {
		use glam::UVec3;
		use saga_alloc::collections::CommandBucket;

		use super::*;

		type Distance = u16;
		type TextureHandle = u32;

		struct GbufferKey(u64);

		struct RenderContext;

		struct Renderer {
			lighting: CommandBucket<Distance, RenderContext>,
			shadow_map: CommandBucket<Distance, RenderContext>,
			gbuffer: CommandBucket<u64, RenderContext>,
		}

		pub struct RenderLayer {
			viewport_size: UVec3,
			render_targets: FixedVec<TextureHandle, 8>,
		}

		struct MeshComponent {
			material: u32,
			aabb: u32,
			vertex_layout: u32,
			vertex_buffer: u32,
			index_buffer: u32,
			index_count: u32,
		}

		struct DrawIndexed {
			vertex_layout_handle: u32,
			vertex_buffer: u32,
			index_buffer: u32,
			index_count: u32,
			start_index: u32,
			base_vertex: u32,
		}

		impl saga_alloc::collections::command_queue::Command for DrawIndexed {
			type Context = RenderContext;
			// fn apply(self, world: &mut World) {
			// 	// Implementation for drawing indexed geometry
			// }

			fn execute(self, ctx: &mut Self::Context) {
				// Implementation for drawing indexed geometry
			}
		}

		#[test]
		fn test_component_info_iter() {
			let mut lighting = CommandBucket::<Distance, RenderContext>::new();
			let mut shadow_map = CommandBucket::<Distance, RenderContext>::new();
			let mut gbuffer = CommandBucket::<u64, RenderContext>::new();

			let mut mesh_components: Vec<MeshComponent> = Vec::new();
			fn generate_key(aabb: u32, material: u32) -> u64 { (aabb as u64) ^ (material as u64) }

			// mesh_components.extend();

			for mesh in mesh_components.iter() {
				gbuffer
					.record(
						generate_key(mesh.aabb, mesh.material),
						DrawIndexed {
							vertex_layout_handle: mesh.vertex_layout,
							vertex_buffer: mesh.vertex_buffer,
							index_buffer: mesh.index_buffer,
							index_count: mesh.index_count,
							start_index: 0,
							base_vertex: 0,
						},
					)
					.unwrap();
			}
		}
	}
}

pub mod archetype {
	use std::{
		alloc::Layout,
		any::TypeId,
		fmt::{Debug, Display},
		mem::{ManuallyDrop, MaybeUninit, needs_drop},
		ptr::NonNull,
	};

	use saga_alloc::{
		AllocError,
		Allocator,
		Global,
		allocator::{Arena, policies::ExponentialGrowth, pool::PoolAllocator},
		boxed::Box,
		collections::Vec,
	};
	use saga_core::{
		alloc::LayoutExt,
		defer,
		mem::Alignment,
		ptr::{PtrExt, Unique, non_null::NonNullExt},
		scope_guard::ScopeGuard,
	};
	use log::{debug, info};

	use super::{
		ArchetypeEntityAllocator,
		ArchetypeHash,
		ComponentId,
		EntityId,
		calculate_hash,
		component::{Component, ComponentInfo},
		entity::{Entity, EntityLocation, EntityManager},
	};

	#[derive(Debug)]
	pub struct Archetype<A: Allocator> {
		// The current hash of the archetype, based on its component types.
		// This is used to quickly identify archetypes with the same set of components.
		// But there is a small chance of collision, so we also check the component types when
		pub(super) hash: ArchetypeHash,
		pub(super) table: Table<A>,
	}

	impl<A: Allocator> Drop for Archetype<A> {
		fn drop(&mut self) { info!("Archetype({:x}): dropped", self.hash) }
	}

	impl<A: Allocator> Archetype<A> {
		pub fn new_in(table: Table<A>) -> Self
		where
			A: Clone,
		{
			Self {
				hash: calculate_hash(table.columns.iter().map(|col| col.item_id)),
				table,
				// allocator: alloc,
			}
		}

		pub const fn len(&self) -> usize { self.table.len() }

		pub const fn is_empty(&self) -> bool { self.table.is_empty() }

		pub fn all(&self, column_ids: impl Iterator<Item = ComponentId> + Clone) -> bool {
			let len = match column_ids.size_hint() {
				(0, Some(0)) => return self.is_empty(),
				(lower, Some(upper)) if lower == upper => lower,
				_ => column_ids.clone().count(),
			};

			if len != self.table.columns.len() {
				return false;
			}

			for col in self.table.columns.iter() {
				if !column_ids.clone().any(|c| c == col.item_id) {
					return false;
				}
			}

			true
		}

		pub fn components(&self) -> impl Iterator<Item = ComponentId> + '_ {
			self.table.columns.iter().map(|col| col.item_id)
		}

		pub fn contains(&self, component: impl IntoIterator<Item = ComponentId>) -> bool {
			component
				.into_iter()
				.all(|ty| self.table.columns.iter().any(|col| col.item_id == ty))
		}

		pub fn recalculate_id(&mut self) {
			self.hash = calculate_hash(self.table.columns.iter().map(|col| col.item_id));
		}

		/// Removes the entity from the archetype, and updates the EntityManager to point to the new location of the swapped entity.
		pub fn remove(&mut self, entities: &mut EntityManager, entity: Entity) {
			let Some(loc) = entities.get(entity).copied() else { return };
			let Some(swapped_entity) = self.table.swap_remove_row(loc.row) else { return };
			entities.insert(swapped_entity, loc);
		}

		pub fn remove_forget(&mut self, entities: &mut EntityManager, entity: Entity) {
			let Some(loc) = entities.get(entity).copied() else { return };

			let _ = self.table.remove_forget_row(loc.row);
			if !self.table.is_empty() {
				debug_assert!(
					loc.row < self.len() as u32,
					"[BUG]: EntityLocation row is out of bounds"
				);
				let swapped_entity = unsafe { *self.table.entities.get_unchecked(loc.row as usize) };
				entities.insert(swapped_entity, loc);
			}
		}

		pub unsafe fn replace_component<C: Component>(
			&mut self,
			entities: &EntityManager,
			entity: Entity,
			component: C,
		) -> Result<C, C> {
			let Some(ptr) = entities.get(entity) else { return Err(component) };
			Ok(self.table.replace_component_row(ptr.row, component))
		}

		pub unsafe fn set_component<C: Component>(
			&mut self,
			entities: &EntityManager,
			entity: Entity,
			component: C,
		) -> Result<&mut Self, C> {
			let Some(ptr) = entities.get(entity) else { return Err(component) };
			info!("Found {:?} at row {}", entity, ptr.row);
			Ok(self.set_component_row(ptr.row, component))
		}

		pub fn get_component<C: Component>(&self, entities: &EntityManager, entity: Entity) -> Option<&C> {
			let ptr = entities.get(entity)?;
			self.get_component_row::<C>(ptr.row)
		}

		pub fn get_component_mut<C: Component>(&mut self, entities: &EntityManager, entity: Entity) -> Option<&mut C> {
			let ptr = entities.get(entity)?;
			self.get_component_mut_row::<C>(ptr.row)
		}

		pub fn get_component_row<C: Component>(&self, row_index: u32) -> Option<&C> {
			let len = self.table.len();
			let column = self.table.column_for(C::type_id())?;
			Some(unsafe { &column.data::<C>(len)[row_index as usize] })
		}

		pub fn get_component_mut_row<C: Component>(&mut self, row_index: u32) -> Option<&mut C> {
			let len = self.table.len();
			let column = self.table.column_mut_for(C::type_id())?;
			Some(unsafe { &mut column.data_mut::<C>(len)[row_index as usize] })
		}

		pub fn set_component_row<C: Component>(&mut self, row_index: u32, value: C) -> &mut Self {
			self.table.set_component_row(row_index, value);
			self
		}
	}

	impl<A: Allocator> PartialEq for Archetype<A> {
		fn eq(&self, other: &Self) -> bool {
			match self.hash != other.hash {
				true => false,
				false => {
					self.table.columns.len() == other.table.columns.len()
						&& self
							.table
							.columns
							.iter()
							.all(|k| other.table.columns.iter().any(|l| l.item_id == k.item_id))
				},
			}
		}
	}

	// https://docs.rs/bevy_ecs/latest/src/bevy_ecs/storage/sparse_set.rs.html#381-385
	// https://docs.rs/bevy_ecs/latest/src/bevy_ecs/storage/table/mod.rs.html#191-194
	pub struct Table<A: Allocator = Global> {
		// NOTE: Should entities be just another column instead of a separate Vec?
		pub entities: Vec<Entity, A>,
		pub columns: ManuallyDrop<Box<[Column<A>], Global>>,
		// pub allocator: A, // Maybe store each column's allocator here instead by using a Allocatorlist?
	}

	impl<A: Allocator + Clone> Table<A> {
		pub fn new(components: impl ExactSizeIterator<Item = ComponentInfo>) -> Self
		where
			A: Default,
		{
			Self::new_in(components, A::default())
		}

		pub fn new_in(
			components: impl IntoIterator<Item = ComponentInfo> + ExactSizeIterator<Item = ComponentInfo>,
			alloc: A,
		) -> Self {
			let mut columns = Vec::new_in(Global);
			columns.reserve_exact(components.len());
			for info in components {
				columns.push(Column::new_in(
					ColumnDescriptor {
						item_name: info.name,
						item_id: info.id,
						item_layout: info.layout,
						item_drop: info.drop,
					},
					alloc.clone(),
				));
			}
			columns.sort_by(|a, b| a.item_id.cmp(&b.item_id));

			info!(
				"Table: Created with columns: {}",
				ColumnsFormatter {
					cols: &columns,
					rows: 0
				}
			);

			Self {
				columns: ManuallyDrop::new(columns.into_boxed_slice()),
				entities: Vec::new_in(alloc),
				// entities: Vec::new_in(ArchetypeEntityAllocator::default()),
			}
		}
	}

	impl<A: Allocator> Table<A> {
		pub const fn capacity(&self) -> usize { self.entities.capacity() }

		pub const fn len(&self) -> usize { self.entities.len() }

		pub const fn is_empty(&self) -> bool { self.entities.is_empty() }

		pub fn contains(&self, component: impl IntoIterator<Item = ComponentId>) -> bool {
			component.into_iter().all(|ty| self.column_for(ty).is_some())
		}

		pub fn column_for(&self, component: ComponentId) -> Option<&Column<A>> {
			self.columns.iter().find(|col| col.item_id == component)
		}

		pub fn column_data_for<C: Component>(&self) -> Option<&[C]> {
			self.columns
				.iter()
				.find(|col| col.item_id == C::type_id())
				.map(|col| unsafe { col.data::<C>(self.len()) })
		}

		pub fn column_mut_for(&mut self, component: ComponentId) -> Option<&mut Column<A>> {
			self.columns.iter_mut().find(|col| col.item_id == component)
		}

		pub fn column_data_mut_for<C: Component>(&mut self) -> Option<&mut [C]> {
			let len = self.len();
			self.columns
				.iter_mut()
				.find(|col| col.item_id == C::type_id())
				.map(|col| unsafe { col.data_mut::<C>(len) })
		}

		pub unsafe fn move_to<A2: Allocator>(&mut self, dst: &mut Table<A2>, row: u32) -> (u32, Option<Entity>) {
			debug_assert!((row as usize) < self.len());

			let new_row = dst.allocate(self.entities.swap_remove(row as usize));
			// Update the storage/columns for all of the existing components on the entity.
			let len = self.len();
			for col in self.columns.iter_mut() {
				match dst.column_mut_for(col.item_id) {
					Some(new_col) => {
						debug_assert!(col.name == new_col.name);
						debug_assert!(col.item_id == new_col.item_id);
						debug_assert!(col.item_layout == new_col.item_layout);

						// 1. Swap remove the component from the old column.
						let row = unsafe { col.swap_remove_dynamic(row, len) };

						// 2. Copy the component from the old column to the new column.
						unsafe {
							new_col
								.get_mut(new_row)
								.cast::<u8>()
								.copy_from_nonoverlapping(row.cast::<u8>(), col.item_layout.size())
						};
					},
					_ => {
						// Component doesn't exist in the destination table, so just drop it.
						unsafe {
							let value = col.swap_remove_dynamic(row, len);
							col.drop(value);
						}
					},
				}
			}

			(
				new_row,
				match row == self.len() as u32 {
					true => None,
					false => Some(unsafe { *self.entities.get_unchecked(row as usize) }),
				},
			)
		}

		pub unsafe fn reserve_rows(&mut self, capacity: usize, additional: usize) {
			info!("Table: Growing from {} to {} rows", capacity, capacity + additional);

			self.columns
				.iter_mut()
				.for_each(|col| unsafe { col.reserve(capacity, additional) });
		}

		/// Allocates a new row in the archetype for the given entity, returning the row index.
		pub fn allocate(&mut self, entity: Entity) -> Row {
			let row = self.len() as Row;
			info!("{}: Adding at row {}", entity, row);

			if let Err(entity) = self.entities.push_within_capacity(entity) {
				info!("Reserving space for more entities in table");
				let old_capacity = self.entities.capacity();
				self.entities.push(entity);
				unsafe { self.reserve_rows(old_capacity, self.entities.capacity() - old_capacity) };
			}

			row
		}

		pub fn replace_component_row<C: Component>(&mut self, row: Row, value: C) -> C {
			if row >= self.len() as Row {
				info!("Row index {} out of bounds", row);
				return value;
			}

			let column = self.column_mut_for(C::type_id()).unwrap();
			unsafe { column.replace_unchecked(row, value) }
		}

		pub fn set_component_row<C: Component>(&mut self, row: u32, value: C) -> &mut Self {
			if row >= self.len() as Row {
				info!("Row index {} out of bounds", row);
				return self;
			}

			let column = self.column_mut_for(C::type_id()).unwrap();
			unsafe { column.set(row, value) };

			info!("{}: Set at row {}", C::name(), row);

			self
		}

		pub fn remove(&mut self, entity: EntityLocation) { self.swap_remove_row(entity.row); }

		pub fn swap_remove_row(&mut self, row: Row) -> Option<Entity> {
			if row >= self.len() as Row {
				return None;
			}

			let len = self.len();
			for col in self.columns.iter_mut() {
				unsafe {
					let value = col.swap_remove_dynamic(row, len);
					col.drop(value);
				}
			}

			Some(self.entities.swap_remove(row as usize))
		}

		pub fn remove_forget_row(&mut self, row: u32) -> Option<Entity> {
			if row >= self.len() as Row {
				return None;
			}

			let len = self.len() as Row;
			for col in self.columns.iter_mut() {
				let to_remove = unsafe { col.get(row) }; // col[row_index]

				// If this is a ZST or len <= 1, we don't need to do anything else we do a swap_remove
				if !col.is_zst() && len > 1 {
					unsafe {
						// We replace col[index] with the last element. Note that if the
						// bounds check above succeeds there must be a last element (which
						// can be col[index] itself).
						to_remove
							.cast::<u8>()
							.copy_from_nonoverlapping(col.get(len - 1).cast::<u8>(), col.item_layout.size());
					}
				}
			}

			Some(self.entities.swap_remove(row as usize))
		}
	}

	impl<A: Allocator> Drop for Table<A> {
		fn drop(&mut self) {
			info!("Table: Dropping {} columns and {} rows", self.columns.len(), self.len());

			let columns = unsafe { ManuallyDrop::take(&mut self.columns) };
			let mut columns = Vec::from(columns);
			for mut col in columns.drain(..).map(ManuallyDrop::new) {
				unsafe { col.destroy(self.capacity(), self.len()) };
			}
			drop(columns);

			info!("Table: dropped");
		}
	}

	impl<A: Allocator + Debug> Debug for Table<A> {
		fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
			f.debug_struct("Table")
				.field("entities", &self.entities)
				.field(
					"columns",
					&ColumnsFormatter {
						cols: &self.columns,
						rows: self.len(),
					},
				)
				.finish()
		}
	}

	// https://docs.rs/bevy_ecs/latest/src/bevy_ecs/storage/blob_array.rs.html
	// https://docs.rs/bevy_ecs/latest/bevy_ecs/storage/struct.Column.html
	// https://rust-lang.github.io/api-guidelines/dependability.html#dynamic-enforcement-with-opt-out

	type ColumnAllocator<A> = Arena<ExponentialGrowth, A>;

	#[derive(Debug, Clone, Copy)]
	pub struct ColumnDescriptor {
		pub item_name: &'static str,
		pub item_id: ComponentId,
		pub item_layout: Layout,
		pub item_drop: Option<unsafe fn(NonNull<()>)>,
	}

	type Row = u32;

	pub struct Column<A: Allocator> {
		pub name: &'static str,

		pub item_id: ComponentId,
		pub item_layout: Layout,
		// None if the underlying type doesn't need to be dropped
		// This drop is for each individual item in the column
		// not for the column itself
		pub item_drop: Option<unsafe fn(NonNull<()>)>,
		pub data: Unique<u8>,

		allocator: ColumnAllocator<A>,

		#[cfg(debug_assertions)]
		capacity: usize,
	}

	impl<A: Allocator> Column<A> {
		pub fn new(desc: ColumnDescriptor) -> Self
		where
			A: Default,
		{
			Self::new_in(desc, A::default())
		}

		pub fn of<T: 'static>() -> Self
		where
			A: Default,
		{
			Self::new(ColumnDescriptor {
				item_name: core::any::type_name::<T>(),
				item_id: ComponentId::of::<T>(),
				item_layout: Layout::new::<T>(),
				item_drop: needs_drop::<T>().then_some(|ptr| unsafe { ptr.cast::<T>().drop_in_place() }),
			})
		}

		pub fn with_capacity(desc: ColumnDescriptor, capacity: usize) -> Result<Self, AllocError>
		where
			A: Default,
		{
			Self::with_capacity_in(desc, capacity, A::default())
		}

		pub fn new_in(desc: ColumnDescriptor, alloc: A) -> Self {
			Self {
				name: desc.item_name,
				item_id: desc.item_id,
				item_layout: desc.item_layout,
				item_drop: desc.item_drop,
				data: Unique::dangling(),
				allocator: ColumnAllocator::new_in(Default::default(), alloc),
				#[cfg(debug_assertions)]
				capacity: if desc.item_layout.size() == 0 { usize::MAX } else { 0 },
			}
		}

		pub fn with_capacity_in(desc: ColumnDescriptor, capacity: usize, alloc: A) -> Result<Self, AllocError> {
			Ok(Self {
				name: desc.item_name,
				item_id: desc.item_id,
				item_layout: desc.item_layout,
				item_drop: desc.item_drop,
				data: Unique::from(alloc.allocate(desc.item_layout.repeat(capacity).unwrap().0)?.cast()),
				allocator: ColumnAllocator::new_in(Default::default(), alloc),
				#[cfg(debug_assertions)]
				capacity: if desc.item_layout.size() == 0 { usize::MAX } else { capacity },
			})
		}

		pub fn with_of_in<T: 'static>(capacity: usize, alloc: A) -> Result<Self, AllocError> {
			Self::with_capacity_in(
				ColumnDescriptor {
					item_name: core::any::type_name::<T>(),
					item_id: ComponentId::of::<T>(),
					item_layout: Layout::new::<T>(),
					item_drop: needs_drop::<T>().then_some(|ptr| unsafe { ptr.cast::<T>().drop_in_place() }),
				},
				capacity,
				alloc,
			)
		}
	}

	impl<A: Allocator> Column<A> {
		pub const fn is_zst(&self) -> bool { self.item_layout.size() == 0 }

		pub fn debug_assert_type<T: 'static>(&self) {
			debug_assert!(ComponentId::of::<T>() == self.item_id, "TypeId mismatch");
			debug_assert!(self.item_layout.size() == size_of::<T>() && self.item_layout.align() <= align_of::<T>());
		}

		/// Reserves space for `additional` more elements to be inserted in the given column.
		///
		/// # Safety
		///
		/// - The caller must ensure that the current capacity is correct.
		/// - If the column is a ZST, this function does nothing.
		/// - The caller must ensure that no other references to the column's data exist while this function is called.
		pub unsafe fn reserve(&mut self, capacity: usize, additional: usize) {
			if self.is_zst() {
				info!("Column({}): ZST, no need to reserve", self.name);
				return;
			}

			info!(
				"Column({}): growing from {} to {}",
				self.name,
				capacity,
				capacity + additional
			);

			#[cfg(debug_assertions)]
			debug_assert!(capacity == self.capacity, "Current capacity is out of date");

			let old_layout = self.item_layout.repeat(capacity).unwrap().0;
			let new_layout = self.item_layout.repeat(capacity + additional).unwrap().0;

			unsafe {
				let data = match capacity {
					0 => self.allocator.allocate(new_layout),
					capacity => self.allocator.grow(self.data.as_non_null_ptr(), old_layout, new_layout),
				}
				.unwrap();

				info!(
					"Column({}): reallocated with capacity {:?}",
					self.name,
					data.len() / self.item_layout.size()
				);

				debug_assert!(data.len() >= new_layout.size());
				debug_assert!(PtrExt::is_aligned_to(
					data.as_ptr(),
					Alignment::from_layout(&self.item_layout)
				));

				self.data = Unique::from(data.cast::<u8>());
			}

			#[cfg(debug_assertions)]
			{
				self.capacity += additional;
			}
		}

		pub unsafe fn data<T: 'static>(&self, len: usize) -> &[T] {
			debug_assert!(ComponentId::of::<T>() == self.item_id, "TypeId mismatch");
			debug_assert!(self.item_layout.size() == size_of::<T>() && self.item_layout.align() <= align_of::<T>());
			#[cfg(debug_assertions)]
			debug_assert!(len <= self.capacity, "Length out of bounds");

			unsafe { NonNull::slice_from_raw_parts(self.data.cast::<T>().as_non_null_ptr(), len).as_ref() }
		}

		pub unsafe fn data_mut<T: 'static>(&mut self, len: usize) -> &mut [T] {
			debug_assert!(ComponentId::of::<T>() == self.item_id, "TypeId mismatch");
			debug_assert!(
				self.item_layout.size() == size_of::<T>() && self.item_layout.align() <= align_of::<T>(),
				"Layout mismatch"
			);
			#[cfg(debug_assertions)]
			debug_assert!(len <= self.capacity, "Length out of bounds");

			unsafe { NonNull::slice_from_raw_parts(self.data.cast::<T>().as_non_null_ptr(), len).as_mut() }
		}

		pub unsafe fn get(&self, row: Row) -> NonNull<[u8]> {
			let row = row as usize;
			#[cfg(debug_assertions)]
			debug_assert!(row < self.capacity, "Index out of bounds");
			unsafe {
				NonNull::slice_from_raw_parts(
					self.data.as_non_null_ptr().byte_add(row * self.item_layout.size()),
					self.item_layout.size(),
				)
			}
		}

		pub unsafe fn get_mut(&mut self, row: Row) -> NonNull<[u8]> {
			let row = row as usize;
			#[cfg(debug_assertions)]
			debug_assert!(row < self.capacity, "Index out of bounds");
			unsafe {
				NonNull::slice_from_raw_parts(
					self.data.as_non_null_ptr().byte_add(row * self.item_layout.size()),
					self.item_layout.size(),
				)
			}
		}

		/// Sets the value at the given row to the given value.
		///
		/// # Safety
		/// - The caller must ensure that the row is within bounds.
		/// - The caller must ensure that the type `T` matches the column's type.
		/// - The caller must ensure that the row is not currenty occupied by a value that needs to be dropped.
		pub unsafe fn set<T: 'static>(&mut self, row: Row, value: T) {
			#[cfg(debug_assertions)]
			debug_assert!((row as usize) < self.capacity, "Index out of bounds");
			self.debug_assert_type::<T>();

			unsafe { self.get_mut(row).cast::<T>().write(value) };
		}

		pub unsafe fn set_dynamic(&mut self, row: Row, value: NonNull<[u8]>) {
			let row = row as usize;

			#[cfg(debug_assertions)]
			debug_assert!(row < self.capacity, "Index out of bounds");
			debug_assert!(self.item_layout.size() == value.len());

			unsafe {
				self.data
					.as_non_null_ptr()
					.add(row * self.item_layout.size())
					.copy_from_nonoverlapping(value.cast::<u8>(), value.len());
			}
		}

		/// Replaces the value at the given row with the given value, returning the old value.
		///
		/// # Safety
		/// - The caller must ensure that the type `T` matches the column's type.
		/// - The caller must ensure that the row is within bounds.
		/// - The caller must ensure that the row is initialized else this will result in undefined behavior.
		/// - The caller must ensure that the row is currently occupied by a value that can be safely moved out.
		pub unsafe fn replace_unchecked<T: 'static>(&mut self, row: u32, value: T) -> T {
			self.debug_assert_type::<T>();
			unsafe { self.get_mut(row).cast::<T>().replace(value) }
		}

		pub unsafe fn replace_dynamic_unchecked(
			&mut self,
			row: u32,
			value: NonNull<[u8]>,
			old_value_out: NonNull<[u8]>,
		) {
			debug_assert!(value.len() == old_value_out.len());
			debug_assert!(value.len() == self.item_layout.size());
			#[cfg(debug_assertions)]
			debug_assert!((row as usize) < self.capacity, "Index out of bounds");

			info!("{}: Replaced at row {}", self.name, row);

			unsafe {
				old_value_out
					.cast::<u8>()
					.copy_from_nonoverlapping(self.get(row).cast::<u8>(), self.item_layout.size());

				self.set_dynamic(row, value);
			}
		}

		pub unsafe fn swap_remove<T: 'static>(&mut self, row: Row, len: usize) -> T {
			self.debug_assert_type::<T>();
			// TODO: Since layout of T is known, we can optimize a few things compared to the dynamic version.
			unsafe { self.swap_remove_dynamic(row, len).cast::<T>().read() }
		}

		/// Removes the value at the given row, replacing it with the last value in the column.
		///
		/// # Safety
		/// - The caller must ensure that the column is not empty.
		/// - The caller must ensure that the `row` is within bounds.
		/// - The caller must ensure that `len` is the current length of the column.
		/// - The caller must ensure that the row is currently occupied by a value that can be safely moved out.
		pub unsafe fn swap_remove_dynamic(&mut self, row: Row, len: usize) -> NonNull<[u8]> {
			#[cfg(debug_assertions)]
			debug_assert!((row as usize) < self.capacity, "Index out of bounds");

			// Transfer ownership of the old value out of the vector, so it can be dropped.
			// SAFETY:
			// - `destination` was obtained from a `PtrMut` in this vector, which ensures it is non-null,
			//   well-aligned for the underlying type, and has proper provenance.
			// - The storage location will get overwritten with `value` later, which ensures
			//   that the element will not get observed or double dropped later.
			// - If a panic occurs, `self.len` will remain `0`, which ensures a double-drop
			//   does not occur. Instead, all elements will be forgotten.
			let to_remove = unsafe { self.get_mut(row as Row) }.cast::<u8>(); // col[row]
			let to_keep = match !self.is_zst() && len > 1 {
				true => unsafe { self.get((len - 1) as Row) }.cast::<u8>(),
				false => to_remove,
			};

			if to_remove == to_keep {
				// If the source and destination are the same, we are done.
				return NonNull::slice_from_raw_parts(to_remove, self.item_layout.size());
			}

			// Copy the new value into the vector, overwriting the previous value.
			// SAFETY:
			// - The value behind `src` will only be dropped if the above branch panics,
			//   so it must still be initialized and it is safe to transfer ownership into the vector.
			// - `src` and `dst` were obtained from different memory locations,
			//   both of which we have exclusive access to, so they are guaranteed not to overlap.
			unsafe {
				core::ptr::swap_nonoverlapping(to_keep.as_ptr(), to_remove.as_ptr(), self.item_layout.size());
				self.get((len - 1) as Row) // col[len - 1]
			}
		}

		pub unsafe fn clear(&mut self, len: usize) {
			if let Some(drop_fn) = self.item_drop {
				for i in 0..len {
					unsafe { drop_fn(self.get_mut(i as Row).cast::<()>()) }
				}
			}

			info!("Column({}): cleared {} items", self.name, len);
		}

		pub unsafe fn drop(&mut self, value: NonNull<[u8]>) {
			if let Some(drop_fn) = self.item_drop {
				unsafe { drop_fn(value.cast::<()>()) }
			}

			info!("Column({}): dropped item", self.name);
		}

		/// Deallocates the column's data and drops all items in the column.
		/// # Safety
		/// - The caller must ensure that no other references to the column's data exist while this function is called.
		/// - The caller must ensure that the capacity and length are correct.
		/// - After calling this function, the column must not be used again - this is effectively a manual drop.
		pub unsafe fn destroy(&mut self, capacity: usize, len: usize) {
			#[cfg(debug_assertions)]
			debug_assert!(self.capacity == capacity, "Capacity out of date");

			if let Some(drop_fn) = self.item_drop {
				// if let Some(drop) = self.item_drop {
				// 	// We set `self.drop` to `None` before dropping elements for unwind safety. This ensures we don't
				// 	// accidentally drop elements twice in the event of a drop impl panicking.
				// 	self.item_drop = None;

				// 	// This closure will run in case `drop()` panics,
				// 	// which ensures that `value` does not get forgotten.
				// 	// let on_unwind = ScopeGuard::new((), |_| drop(value));

				// 	unsafe { drop(dst.cast::<()>()) };

				// 	// If the above code does not panic, make sure that `value` doesn't get dropped.
				// 	// core::mem::forget(on_unwind);

				// 	self.item_drop = Some(drop);
				// }

				for i in 0..len {
					unsafe { drop_fn(self.get_mut(i as Row).cast::<()>()) }
				}
			}

			if capacity == 0 || self.is_zst() {
				#[cfg(debug_assertions)]
				{
					self.capacity = 0;
				}

				info!("Column({}): no data to deallocate", self.name);
				return;
			}

			if !self.is_zst() {
				unsafe {
					self.allocator.deallocate(
						self.data.as_non_null_ptr(),
						self.item_layout.repeat(capacity).unwrap_unchecked().0,
					)
				};

				info!("Column({}): deallocated data", self.name);
			}

			#[cfg(debug_assertions)]
			{
				self.capacity = 0;
			}
		}
	}

	impl<A: Allocator> Drop for Column<A> {
		fn drop(&mut self) {
			match cfg!(debug_assertions) {
				true => {
					panic!("Dropping Column without deallocating data. Memory leak!")
				},
				false => {
					log::warn!("Dropping Column without deallocating data. Memory leak!")
				},
			}
		}
	}

	struct ColumnFormatter<'a, A: Allocator> {
		col: &'a Column<A>,
		rows: usize,
	}

	impl<A: Allocator + Debug> Debug for ColumnFormatter<'_, A> {
		fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
			f.debug_struct("Column")
				.field("item_id", &self.col.item_id)
				.field("item_layout", &self.col.item_layout)
				.field("data", &self.col.data)
				.field("rows", &self.rows)
				.field("allocator", &self.col.allocator)
				.finish()
		}
	}

	impl<A: Allocator> Display for ColumnFormatter<'_, A> {
		fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "Column({})", self.col.name) }
	}

	struct ColumnsFormatter<'a, A: Allocator> {
		cols: &'a [Column<A>],
		rows: usize,
	}

	impl<A: Allocator + Debug> Debug for ColumnsFormatter<'_, A> {
		fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
			f.debug_list()
				.entries(self.cols.iter().map(|col| ColumnFormatter { col, rows: self.rows }))
				.finish()
		}
	}

	impl<A: Allocator> Display for ColumnsFormatter<'_, A> {
		fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
			f.write_str("[")?;
			for (i, col) in self.cols.iter().enumerate() {
				if i > 0 && i < self.cols.len() {
					f.write_str(", ")?;
				}
				f.write_fmt(format_args!("Column({})", col.name))?;
			}
			f.write_str("]")
		}
	}
}

pub mod entity {
	use std::{
		collections::HashMap,
		fmt::Display,
		ops::{Index, IndexMut},
	};

	use saga_core::num::NonMax;
	use log::debug;
	use saga_sync::atomic::{Ordering, Primitive};

	use super::{EntityId, NoOpHash};

	type EntityMap = HashMap<EntityId, EntityLocation, NoOpHash>;

	// #[derive(Copy, Clone, Debug, PartialEq)]
	// 	pub struct EntityLocation {
	//     /// The ID of the [`Archetype`] the [`Entity`] belongs to.
	//     ///
	//     /// [`Archetype`]: crate::archetype::Archetype
	//     pub archetype_id: ArchetypeId,

	//     /// The index of the [`Entity`] within its [`Archetype`].
	//     ///
	//     /// [`Archetype`]: crate::archetype::Archetype
	//     pub archetype_row: ArchetypeRow,

	//     /// The ID of the [`Table`] the [`Entity`] belongs to.
	//     ///
	//     /// [`Table`]: crate::storage::Table
	//     pub table_id: TableId,

	//     /// The index of the [`Entity`] within its [`Table`].
	//     ///
	//     /// [`Table`]: crate::storage::Table
	//     pub table_row: TableRow,
	// }

	#[derive(Debug)]
	pub struct EntityManager {
		counter: <EntityId as Primitive>::Atomic,
		entities: EntityMap,
	}

	impl EntityManager {
		const NULL_ENTITY: u32 = 0;

		#[inline]
		pub const fn new() -> Self {
			Self {
				counter: <EntityId as Primitive>::Atomic::new(const { Self::NULL_ENTITY + 1 }),
				entities: HashMap::with_hasher(NoOpHash),
			}
		}

		#[inline]
		pub fn len(&self) -> usize { self.entities.len() }

		#[inline]
		pub fn is_empty(&self) -> bool { self.entities.is_empty() }

		pub fn reserve(&self) -> Entity { Entity::new(self.counter.fetch_add(1, Ordering::Relaxed), 0) }

		pub fn get(&self, entity: Entity) -> Option<&EntityLocation> { self.entities.get(&entity.id) }

		pub fn get_mut(&mut self, entity: Entity) -> Option<&mut EntityLocation> { self.entities.get_mut(&entity.id) }

		pub fn insert(&mut self, entity: Entity, loc: EntityLocation) -> Option<EntityLocation> {
			debug!("{}: Inserting at {:?}", entity, loc);
			self.entities.insert(entity.id, loc)
		}

		pub fn remove(&mut self, entity: Entity) -> Option<EntityLocation> { self.entities.remove(&entity.id) }
	}

	impl Index<Entity> for EntityManager {
		type Output = EntityLocation;

		fn index(&self, entity: Entity) -> &Self::Output { &self.entities[&entity.id] }
	}

	impl IndexMut<Entity> for EntityManager {
		fn index_mut(&mut self, entity: Entity) -> &mut Self::Output { self.entities.get_mut(&entity.id).unwrap() }
	}

	#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
	pub struct EntityLocation {
		pub archetype_index: Option<NonMax<u32>>,
		pub row: u32,
	}

	impl EntityLocation {
		pub fn new(archetype_index: Option<NonMax<u32>>, row: u32) -> Self { Self { archetype_index, row } }

		pub fn empty(row: u32) -> Self { Self::new(None, row) }
	}

	pub type Generation = u32;

	#[derive(Debug, Clone, Copy)]
	// Ensure this is 8-byte aligned so that the entire struct is represented as a u64.
	// This allows for easy comparison and hashing of the entire Entity struct.
	#[repr(C, align(8))]
	pub struct Entity {
		// Do not reorder the fields here. The ordering is explicitly used by repr(C)
		// to make this struct equivalent to a u64.
		#[cfg(target_endian = "little")]
		pub id: EntityId,
		generation: Generation,
		#[cfg(target_endian = "big")]
		pub id: EntityId,
	}

	impl Entity {
		pub const FIRST_GENERATION: Generation = 0;

		pub const PLACEHOLDER: Self = Self {
			id: EntityId::MAX,
			generation: 0,
		};

		pub fn new(id: EntityId, generation: Generation) -> Self { Self { generation, id } }

		pub fn from_id(id: EntityId) -> Self { Self::new(id, Self::FIRST_GENERATION) }

		#[inline]
		pub const fn is_placeholder(&self) -> bool { self.to_bits() == Self::PLACEHOLDER.to_bits() }

		pub const fn to_bits(self) -> u64 { unsafe { core::mem::transmute(self) } }
	}

	impl Display for Entity {
		fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
			write!(f, "Entity({}, gen={})", self.id, self.generation)
		}
	}

	impl PartialEq for Entity {
		fn eq(&self, other: &Self) -> bool { self.to_bits() == other.to_bits() }
	}

	impl Eq for Entity {}

	impl PartialOrd for Entity {
		fn partial_cmp(&self, other: &Self) -> Option<core::cmp::Ordering> { Some(self.cmp(other)) }
	}

	impl Ord for Entity {
		fn cmp(&self, other: &Self) -> core::cmp::Ordering { self.to_bits().cmp(&other.to_bits()) }
	}

	impl core::hash::Hash for Entity {
		fn hash<H: core::hash::Hasher>(&self, state: &mut H) { self.to_bits().hash(state); }
	}
}

pub mod component {
	use saga_core::{
		alloc::Layout,
		any::TypeId,
		ops::{Index, IndexMut, Range},
		ptr::NonNull,
		slice,
	};

	use saga_alloc::{Allocator, Global, boxed::Box, collections::Vec};

	use variadics_please::all_tuples;

	use super::{ComponentId, World, archetype::Column};

	pub trait Bundle {
		fn components(ids: &mut impl FnMut(ComponentId));
	}

	pub unsafe trait BundleIntoComponents {
		fn into_components(self);
	}

	impl<C: Component> Bundle for C {
		fn components(ids: &mut impl FnMut(ComponentId)) { ids(C::type_id()); }
	}

	unsafe impl<C: Component> BundleIntoComponents for C {
		fn into_components(self) {
			let mut value = core::mem::MaybeUninit::new(self);
			// SAFETY:
			// - This macro shadows a MaybeUninit value that took ownership of the original value.
			//   it is impossible to refer to the original value, preventing further access after
			//   the `MovingPtr` has been used. `MaybeUninit` also prevents the compiler from
			//   dropping the original value.
			// let $value = unsafe { $crate::MovingPtr::from_value(&mut $value) };
		}
	}

	macro_rules! impl_tuple_bundle {
		($(#[$meta:meta])* $($C:ident),* $(,)?) => {
			$(#[$meta])*
			impl<$($C: Bundle),*> Bundle for ($($C,)*) {
				fn components(ids: &mut impl FnMut(ComponentId)) {
					$(<$C as Bundle>::components(ids);)*
				}
			}
		};
	}

	all_tuples!(
		#[doc(fake_variadic)]
		impl_tuple_bundle,
		1,
		15,
		C
	);

	#[derive(Clone, Copy, Debug)]
	pub struct ComponentInfo {
		pub name: &'static str,
		pub id: ComponentId,
		pub layout: Layout,
		pub drop: Option<unsafe fn(NonNull<()>)>,
	}

	impl<C: Component> From<&C> for ComponentInfo {
		fn from(_component: &C) -> Self { C::info() }
	}

	#[derive(Debug, Clone, Copy)]
	enum ComponentInfoIterOp {
		Add(ComponentInfo),
		Remove(ComponentInfo),
	}

	#[derive(Clone)]
	pub struct ComponentInfoIter<'a, A: Allocator> {
		current_component: slice::Iter<'a, Column<A>>,
		op: Option<ComponentInfoIterOp>,
	}

	impl<'a, A: Allocator> ComponentInfoIter<'a, A> {
		pub fn add(current_component: slice::Iter<'a, Column<A>>, new: ComponentInfo) -> Self {
			Self {
				current_component,
				op: Some(ComponentInfoIterOp::Add(new)),
			}
		}

		pub fn remove(current_component: slice::Iter<'a, Column<A>>, to_remove: ComponentInfo) -> Self {
			Self {
				current_component,
				op: Some(ComponentInfoIterOp::Remove(to_remove)),
			}
		}
	}

	impl<'a, A: Allocator> Iterator for ComponentInfoIter<'a, A> {
		type Item = ComponentInfo;

		fn next(&mut self) -> Option<Self::Item> {
			let col = match self.op? {
				ComponentInfoIterOp::Add(component_info) => match self.current_component.next() {
					Some(col) => col,
					None => {
						self.op = None;
						return Some(component_info);
					},
				},
				ComponentInfoIterOp::Remove(component_info) => loop {
					let col = self.current_component.next()?;
					if col.item_id != component_info.id {
						break col;
					}
					self.op = None;
				},
			};

			Some(ComponentInfo {
				name: col.name,
				id: col.item_id,
				layout: col.item_layout,
				drop: col.item_drop,
			})
		}
	}

	impl<'a, A: Allocator> ExactSizeIterator for ComponentInfoIter<'a, A> {
		fn len(&self) -> usize {
			match self.op {
				Some(ComponentInfoIterOp::Add(_)) => self.current_component.len() + 1,
				Some(ComponentInfoIterOp::Remove(_)) => self.current_component.len() - 1,
				None => self.current_component.len(),
			}
		}
	}

	pub trait DynComponent: Send + Sync + 'static {
		fn get_id(&self) -> ComponentId;
		fn layout(&self) -> Layout;
		unsafe fn destroy(&mut self, ptr: NonNull<u8>);
	}

	impl<T: Component> DynComponent for T {
		fn get_id(&self) -> ComponentId { TypeId::of::<Self>() }
		fn layout(&self) -> Layout { Layout::new::<Self>() }

		unsafe fn destroy(&mut self, ptr: NonNull<u8>) { unsafe { ptr.cast::<Self>().as_ptr().drop_in_place() } }
	}

	// TODO: All components must acutally have a stable type UUID (reasons: Dynamic linking, hot reloading, versioning). For now we just use TypeId.
	pub trait Component: Sized + Send + Sync + 'static {
		const LAYOUT: Layout = Layout::new::<Self>();

		fn name() -> &'static str { core::any::type_name::<Self>() }
		fn type_id() -> ComponentId { TypeId::of::<Self>() }
		fn info() -> ComponentInfo {
			ComponentInfo {
				name: Self::name(),
				id: Self::type_id(),
				layout: Self::LAYOUT,
				drop: core::mem::needs_drop::<Self>().then_some(|ptr| unsafe { ptr.cast::<Self>().drop_in_place() }),
			}
		}

		/// Registers required components.
		///
		/// # Safety
		///
		/// - `_required_components` must only contain components valid in `_components`.
		fn register_required_components(
			_component_id: ComponentId,
			_registry: &mut RequiredComponentsRegistrator<'_, '_>,
		) {
		}
	}

	pub struct RequiredComponentsRegistrator<'a, 'b> {
		// pub components: &'a mut super::component::ComponentRegistry,
		pub components: &'a (),
		pub world: &'b mut World,
	}

	pub struct TypeRegistry {}

	impl Component for u8 {}
	impl Component for u16 {}
	impl Component for u32 {}
	impl Component for u64 {}
	impl Component for u128 {}
	impl Component for usize {}
	impl Component for i8 {}
	impl Component for i16 {}
	impl Component for i32 {}
	impl Component for i64 {}
	impl Component for i128 {}
	impl Component for isize {}
	impl Component for char {}
	impl Component for f32 {}
	impl Component for f64 {}
	impl Component for bool {}
	impl<T: Component> Component for Option<T> {}
	impl<T: Component> Component for core::ops::Range<T> {}
	impl<T: Component> Component for core::ops::RangeInclusive<T> {}
	impl<T: Component> Component for core::ops::RangeFrom<T> {}
	impl<T: Component> Component for core::ops::RangeTo<T> {}
	impl<T: Component> Component for core::ops::RangeToInclusive<T> {}

	impl Component for std::string::String {}
	impl<T: Component, A: Allocator + Send + Sync + 'static> Component for Vec<T, A> {}
	impl<T: Component, A: Allocator + Send + Sync + 'static> Component for Box<T, A> {}
	impl<T: Component, A: Allocator + Send + Sync + 'static> Component for Box<[T], A> {}

	impl Component for &'static std::path::Path {}
	impl Component for std::path::PathBuf {}

	pub struct ErasedComponentStorage {
		data: NonNull<()>,
		clone_component: fn(dst: NonNull<()>, src: NonNull<()>, dst_row: u32, src_row: u32),
		remove: fn(NonNull<()>, u32),
		// cloneType(erased: ErasedComponentStorage, _total_rows: *usize, allocator: Allocator, retval: *ErasedComponentStorage)
		clone_in: fn(&ErasedComponentStorage, Option<&dyn Allocator>) -> ErasedComponentStorage,
		drop: fn(NonNull<()>),
	}

	impl Drop for ErasedComponentStorage {
		fn drop(&mut self) { (self.drop)(self.data); }
	}

	impl ErasedComponentStorage {
		pub fn new<C: Clone, A: Allocator + Default + Clone>(world: &mut World, total_rows: &usize) -> Self {
			Self::new_in::<C, A>(world, total_rows, A::default())
		}

		pub fn new_in<C: Clone, A: Allocator + Clone>(world: &mut World, total_rows: &usize, allocator: A) -> Self {
			let storage = ComponentStorage::<C, A>::new_in(*total_rows, allocator);

			fn clone_component<C: Clone, A: Allocator>(dst: NonNull<()>, src: NonNull<()>, src_row: u32, dst_row: u32) {
				let dst = unsafe { dst.cast::<ComponentStorage<C, A>>().as_mut() };
				let src = unsafe { src.cast::<ComponentStorage<C, A>>().as_ref() };
				dst.data[dst_row as usize] = src.data[src_row as usize].clone();
			}

			fn remove<C, A: Allocator>(data: NonNull<()>, row_index: u32) {
				unsafe { data.cast::<ComponentStorage<C, A>>().as_mut() }.remove(row_index);
			}

			fn clone_in<C, A: Allocator + Clone>(
				this: &ErasedComponentStorage,
				allocator: Option<&dyn Allocator>,
			) -> ErasedComponentStorage {
				match allocator {
					Some(_alloc) => {
						todo!("implement allocator-aware clone")
					},
					None => {
						let storage =
							ComponentStorage::<C, A>::new_in(0, this.storage::<C, A>().data.allocator().clone());

						ErasedComponentStorage {
							data: unsafe { NonNull::new_unchecked(Box::into_raw(Box::new(storage))).cast() },
							clone_component: this.clone_component,
							// copy: this.copy,
							remove: this.remove,
							clone_in: this.clone_in,
							drop: this.drop,
						}
					},
				}
			}

			fn drop<C, A: Allocator>(data: NonNull<()>) {
				let _ = unsafe { Box::from_raw_in(data.cast::<ComponentStorage<C, A>>().as_ptr(), Global) };
			}

			Self {
				data: unsafe { NonNull::new_unchecked(Box::into_raw(Box::new(storage))).cast() },
				// copy: copy::<C, A>,
				clone_component: clone_component::<C, A>,
				remove: remove::<C, A>,
				clone_in: clone_in::<C, A>,
				drop: drop::<C, A>,
			}
		}

		pub fn set<C: Component, A: Allocator>(&mut self, row_index: u32, component: C) {
			self.storage_mut::<C, A>().set(row_index, component)
		}

		pub fn get<'a, C: Component, A: Allocator + 'a>(&'a self, row_index: u32) -> Option<&'a C> {
			self.storage::<C, A>().data.get(row_index as usize)
		}

		#[inline]
		pub fn remove(&mut self, row_index: u32) { (self.remove)(self.data, row_index) }

		#[inline]
		pub fn clone_component(&mut self, src: &Self, dst_row: u32, src_row: u32) {
			(self.clone_component)(self.data, src.data, dst_row, src_row)
		}

		// pub fn new(data: NonNull<u8>) -> Self { Self { data } }
		pub fn storage<C, A: Allocator>(&self) -> &ComponentStorage<C, A> { unsafe { self.data.cast().as_ref() } }

		pub fn storage_mut<C, A: Allocator>(&mut self) -> &mut ComponentStorage<C, A> {
			unsafe { self.data.cast().as_mut() }
		}
	}

	impl Clone for ErasedComponentStorage {
		fn clone(&self) -> Self { (self.clone_in)(self, None) }
	}

	enum ComponentCLoneBehavior {
		None,
		Clone,
		Copy,
	}

	/// Represents the storage for a single type of component within a single type of entity.
	///
	/// Database equivalent: a column within a table.
	struct ComponentStorage<C, A: Allocator> {
		/// The actual densely stored component data.
		data: Vec<C, A>,
		// A reference to the total number of entities with the same type as is being stored here.
		total_rows: usize,
	}

	impl<C, A: Allocator> ComponentStorage<C, A> {
		pub fn new(total_rows: usize) -> Self
		where
			A: Default,
		{
			Self::new_in(total_rows, A::default())
		}

		pub fn new_in(total_rows: usize, allocator: A) -> Self {
			Self {
				data: Vec::new_in(allocator),
				total_rows,
			}
		}

		pub fn set(&mut self, row_index: u32, component: C) {
			let row_index = row_index as usize;
			match self.data.get_mut(row_index) {
				Some(slot) => *slot = component,
				None => self.data.push(component),
			}
		}

		pub fn remove(&mut self, row_index: u32) {
			if (row_index as usize) < self.data.len() {
				self.data.swap_remove(row_index as usize);
			}
		}

		pub fn clone_component(&mut self, src: &Self, dst_row: u32, src_row: u32)
		where
			C: Clone,
		{
			self[dst_row] = src[src_row].clone();
		}
	}

	impl<C, A: Allocator> Index<u32> for ComponentStorage<C, A> {
		type Output = C;

		fn index(&self, index: u32) -> &Self::Output { &self.data[index as usize] }
	}

	impl<C, A: Allocator> Index<Range<u32>> for ComponentStorage<C, A> {
		type Output = [C];

		fn index(&self, index: Range<u32>) -> &Self::Output { &self.data[index.start as usize..index.end as usize] }
	}

	impl<C, A: Allocator> IndexMut<u32> for ComponentStorage<C, A> {
		fn index_mut(&mut self, index: u32) -> &mut Self::Output { &mut self.data[index as usize] }
	}

	impl<C, A: Allocator> IndexMut<Range<u32>> for ComponentStorage<C, A> {
		fn index_mut(&mut self, index: Range<u32>) -> &mut Self::Output {
			&mut self.data[index.start as usize..index.end as usize]
		}
	}
}

pub mod system {
	// https://docs.rs/bevy/latest/bevy/ecs/system/trait.SystemParam.html
	use std::{
		fmt::Debug,
		ops::{Deref, DerefMut},
	};

	use variadics_please::all_tuples;

	use saga_alloc::{Allocator, boxed::Box};

	use super::{ComponentId, Resource, world::World};

	pub type BoxedSystem<A, In = ()> = Box<dyn System<A, In = In>>;

	pub type SystemIn<'a, S, A> = <<S as System<A>>::In as SystemInput>::Inner<'a>;

	pub trait System<A: Allocator>: Send + Sync + 'static {
		type In: SystemInput;

		fn archetype_key(&self) -> &[ComponentId];

		fn run(&mut self, world: &mut World);
		// fn run(&mut self, time: &Time, archetype: &Archetype<A>, input: SystemIn<'_, Self, A>);
	}

	pub trait SystemInput: Sized {
		type Param<'i>: SystemInput;
		type Inner<'i>;

		// Required method
		fn wrap(this: Self::Inner<'_>) -> Self::Param<'_>;
	}

	pub struct Res<'world, R: Resource + ?Sized> {
		pub value: &'world R,
	}

	impl<R: Resource + ?Sized + Debug> Debug for Res<'_, R> {
		fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
			f.debug_tuple("Res").field(&self.value).finish()
		}
	}

	impl<R: Resource + ?Sized> Deref for Res<'_, R> {
		type Target = R;

		fn deref(&self) -> &Self::Target { self.value }
	}

	pub struct ResMut<'world, R: Resource + ?Sized> {
		pub value: &'world mut R,
	}

	impl<R: Resource + ?Sized> Deref for ResMut<'_, R> {
		type Target = R;

		fn deref(&self) -> &Self::Target { self.value }
	}

	impl<R: Resource + ?Sized> DerefMut for ResMut<'_, R> {
		fn deref_mut(&mut self) -> &mut Self::Target {
			// TODO: implement change tracking
			self.value
		}
	}

	#[derive(Debug)]
	pub struct In<T>(pub T);

	impl<T: 'static> SystemInput for In<T> {
		type Param<'i> = In<T>;
		type Inner<'i> = T;

		fn wrap(this: Self::Inner<'_>) -> Self::Param<'_> { In(this) }
	}

	impl<T> Deref for In<T> {
		type Target = T;

		fn deref(&self) -> &Self::Target { &self.0 }
	}

	impl<T> DerefMut for In<T> {
		fn deref_mut(&mut self) -> &mut Self::Target { &mut self.0 }
	}

	#[derive(Debug)]
	pub struct InRef<'i, T: ?Sized>(pub &'i T);

	impl<T: ?Sized + 'static> SystemInput for InRef<'_, T> {
		type Param<'i> = InRef<'i, T>;
		type Inner<'i> = &'i T;

		fn wrap(this: Self::Inner<'_>) -> Self::Param<'_> { InRef(this) }
	}

	impl<'i, T: ?Sized> Deref for InRef<'i, T> {
		type Target = T;

		fn deref(&self) -> &Self::Target { self.0 }
	}

	#[derive(Debug)]
	pub struct InMut<'a, T: ?Sized>(pub &'a mut T);

	impl<T: ?Sized + 'static> SystemInput for InMut<'_, T> {
		type Param<'i> = InMut<'i, T>;
		type Inner<'i> = &'i mut T;

		fn wrap(this: Self::Inner<'_>) -> Self::Param<'_> { InMut(this) }
	}

	impl<'i, T: ?Sized> Deref for InMut<'i, T> {
		type Target = T;

		fn deref(&self) -> &Self::Target { self.0 }
	}

	impl<'i, T: ?Sized> DerefMut for InMut<'i, T> {
		fn deref_mut(&mut self) -> &mut Self::Target { self.0 }
	}

	macro_rules! impl_system_input_tuple {
        ($(#[$meta:meta])* $($name:ident),*) => {
            $(#[$meta])*
            impl<$($name: SystemInput),*> SystemInput for ($($name,)*) {
                type Param<'i> = ($($name::Param<'i>,)*);
                type Inner<'i> = ($($name::Inner<'i>,)*);

                #[expect(
                    clippy::allow_attributes,
                    reason = "This is in a macro; as such, the below lints may not always apply."
                )]
                #[allow(
                    non_snake_case,
                    reason = "Certain variable names are provided by the caller, not by us."
                )]
                #[allow(
                    clippy::unused_unit,
                    reason = "Zero-length tuples won't have anything to wrap."
                )]
                fn wrap(this: Self::Inner<'_>) -> Self::Param<'_> {
                    let ($($name,)*) = this;
                    ($($name::wrap($name),)*)
                }
            }
        };
    }

	all_tuples!(
		#[doc(fake_variadic)]
		impl_system_input_tuple,
		0,
		8,
		I
	);
}

pub mod query {
	use saga_core::{
		arch,
		fmt::{self, Debug},
		marker::PhantomData,
	};
	use std::{any::TypeId, fmt::Formatter, mem::MaybeUninit, ptr::NonNull};

	use variadics_please::all_tuples;

	use saga_alloc::Allocator;
	use log::info;

	use super::{
		ArchetypeAllocator,
		Archetypes,
		ComponentId,
		Resource,
		archetype::{Archetype, Table},
		component::Component,
		entity::{Entity, EntityManager},
		world::{UnsafeWorldCell, World},
	};

	pub trait QueryFilter {
		const IS_ARCHETYPAL: bool = true;
	}

	#[derive(Debug, thiserror::Error)]
	pub enum SingleQueryError {
		#[error("No entities matched the query")]
		NoEntities,
		#[error("Multiple entities matched the query")]
		MultipleEntities,
	}

	pub struct QueryDescriptor<'w, 's, Q: QueryData, F = ()> {
		pub world: &'w mut World,
		pub state: &'s QueryState<Q, F>,
	}

	// https://docs.rs/bevy/latest/bevy/ecs/system/struct.Query.html
	pub struct Query<'world, 's, Q: QueryData, F = ()> {
		world: UnsafeWorldCell<'world>,
		query_state: &'s QueryState<Q, F>,
	}

	impl<'w, 's, Q: QueryData, F> Query<'w, 's, Q, F> {
		pub fn new(desc: QueryDescriptor<'w, 's, Q, F>) -> Self {
			Self {
				world: UnsafeWorldCell::mutable(desc.world),
				query_state: desc.state,
			}
		}

		pub fn single(self) -> Result<Q::Item<'w, 's>, SingleQueryError> {
			let mut iter = self.into_iter();
			let item = iter.next().ok_or(SingleQueryError::NoEntities)?;
			match iter.next() {
				Some(_) => Err(SingleQueryError::MultipleEntities),
				None => Ok(item),
			}
		}

		pub fn iter(&mut self) -> QueryIter<'_, 's, Q, F> { self.reborrow().into_iter() }

		/// Returns a new `Query` reborrowing the access from this one. The current query will be unusable
		/// while the new one exists.
		///
		/// # Example
		///
		/// For example this allows to call other methods or other systems that require an owned `Query` without
		/// completely giving up ownership of it.
		///
		/// ```
		/// # #[derive(Component)]
		/// # struct ComponentA;
		///
		/// fn helper_system(query: Query<&ComponentA>) { /* ... */}
		///
		/// fn system(mut query: Query<&ComponentA>) {
		///     helper_system(query.reborrow());
		///     // Can still use query here:
		///     for component in &query {
		///         // ...
		///     }
		/// }
		/// ```
		pub fn reborrow(&mut self) -> Query<'_, 's, Q, F> {
			// SAFETY: this query is exclusively borrowed while the new one exists, so
			// no overlapping access can occur.
			unsafe { self.reborrow_unsafe() }
		}

		/// Returns a new `Query` reborrowing the access from this one.
		/// The current query will still be usable while the new one exists, but must not be used in a way that violates aliasing.
		///
		/// # Safety
		///
		/// This function makes it possible to violate Rust's aliasing guarantees.
		/// You must make sure this call does not result in a mutable or shared reference to a component with a mutable reference.
		///
		/// # See also
		///
		/// - [`reborrow`](Self::reborrow) for the safe versions.
		pub unsafe fn reborrow_unsafe(&self) -> Query<'_, 's, Q, F> {
			// SAFETY:
			// - This is memory safe because the caller ensures that there are no conflicting references.
			// - The world matches because it was the same one used to construct self.
			unsafe { self.copy_unsafe() }
		}

		/// Returns a new `Query` copying the access from this one.
		/// The current query will still be usable while the new one exists, but must not be used in a way that violates aliasing.
		///
		/// # Safety
		///
		/// This function makes it possible to violate Rust's aliasing guarantees.
		/// You must make sure this call does not result in a mutable or shared reference to a component with a mutable reference.
		///
		/// # See also
		///
		/// - [`reborrow_unsafe`](Self::reborrow_unsafe) for a safer version that constrains the returned `'w` lifetime to the length of the borrow.
		unsafe fn copy_unsafe(&self) -> Query<'w, 's, Q, F> {
			// SAFETY:
			// - This is memory safe because the caller ensures that there are no conflicting references.
			// - The world matches because it was the same one used to construct self.
			Query::new(QueryDescriptor {
				world: unsafe { self.world.world_mut() },
				state: self.query_state,
			})
		}
	}

	impl<'w, 's, Q: QueryData, F> IntoIterator for Query<'w, 's, Q, F> {
		type Item = Q::Item<'w, 's>;
		type IntoIter = QueryIter<'w, 's, Q, F>;

		fn into_iter(self) -> Self::IntoIter {
			// SAFETY:
			// - `self.world` has permission to access the required components.
			// - We consume the query, so mutable queries cannot alias.
			//   Read-only queries are `Copy`, but may alias themselves.
			unsafe { QueryIter::new(self.world, self.query_state) }
		}
	}

	impl<'w, 's, Q: QueryData, F> IntoIterator for &'w mut Query<'w, 's, Q, F> {
		type Item = Q::Item<'w, 'w>;
		type IntoIter = QueryIter<'w, 'w, Q, F>;

		fn into_iter(self) -> Self::IntoIter { self.iter() }
	}

	pub struct QueryCursor<'w, 's, Q: QueryData, F> {
		fetcher: Option<Q::Fetcher<'w, ArchetypeAllocator>>,
		entities: &'w [Entity],

		// archetype: Option<&'w Archetype<ArcheAllocator>>,
		// table: Option<&'w Table>,
		archetype_index: u32,

		// start: either table row or archetype index, depending on whether both `D`'s and `F`'s fetches are dense
		// end: length of the table or length of the archetype, depending on whether both `D`'s and `F`'s fetches are dense
		row_cursor: core::ops::Range<u32>,

		_marker: PhantomData<&'s F>,
	}

	impl<'w, 's, Q: QueryData, F> QueryCursor<'w, 's, Q, F> {
		pub unsafe fn new(world: UnsafeWorldCell<'w>, query_state: &'s QueryState<Q, F>) -> Self {
			let archetype = &unsafe { world.world() }.archetypes[World::EMPTY_ARCHETYPE_ID as usize];
			match Q::matches(&query_state.state, &|id| archetype.table.contains([id])) {
				true => QueryCursor {
					fetcher: Some(unsafe { Q::create_fetcher(world, 0, &query_state.state) }),
					entities: &archetype.table.entities,
					archetype_index: 0,
					row_cursor: 0..(archetype.len() as _),
					_marker: PhantomData,
				},
				false => QueryCursor {
					fetcher: None,
					entities: &[],
					archetype_index: 0,
					row_cursor: 0..0,
					_marker: PhantomData,
				},
			}
		}

		/// How many values will this cursor return at most?
		///
		/// Note that if `F::IS_ARCHETYPAL`, the return value
		/// will be **the exact count of remaining values**.
		fn max_remaining(
			&self,
			entities: &'w EntityManager,
			archetypes: &'w Archetypes,
			query_state: &'s QueryState<Q, F>,
		) -> u32 {
			let mut count = 0;

			for archetype in &archetypes[self.archetype_index as usize..] {
				if Q::matches(&query_state.state, &|id| archetype.table.contains([id])) {
					count += archetype.len() as u32;
				}
			}

			count
		}

		/// Retrieve item returned from most recent `next` call again.
		///
		/// # Safety
		/// The result of `next` and any previous calls to `peek_last` with this row must have been
		/// dropped to prevent aliasing mutable references.
		#[inline]
		unsafe fn peek_last(
			&mut self,
			entity_manager: &'w EntityManager,
			archetypes: &'w [Archetype<ArchetypeAllocator>],
			query_state: &'s QueryState<Q, F>,
		) -> Option<Q::Item<'w, 's>> {
			let row = (self.row_cursor.start..self.row_cursor.end).peekable().last()?;
			// SAFETY: This must have been called previously in `next` as `current_row > 0`
			let archetype_entity = *unsafe {
				archetypes
					.get_unchecked(self.archetype_index as usize)
					.table
					.entities
					.get_unchecked(row as usize)
			};

			// SAFETY:
			//  - `set_archetype` must have been called previously either in `next` or before it.
			unsafe {
				Some(Q::fetch(
					&query_state.state,
					self.fetcher.as_mut()?,
					&entity_manager,
					archetype_entity,
					row,
				))
			}
		}

		// NOTE: If you are changing query iteration code, remember to update the following places, where relevant:
		// QueryIter, QueryIterationCursor, QuerySortedIter, QueryManyIter, QuerySortedManyIter, QueryCombinationIter,
		// QueryState::par_fold_init_unchecked_manual, QueryState::par_many_fold_init_unchecked_manual,
		// QueryState::par_many_unique_fold_init_unchecked_manual
		/// # Safety
		/// `tables` and `archetypes` must belong to the same world that the [`QueryIterationCursor`]
		/// was initialized for.
		/// `query_state` must be the same [`QueryState`] that was passed to `init` or `init_empty`.
		#[inline(always)]
		unsafe fn next(
			&mut self,
			// tables: &'w Tables,
			world: UnsafeWorldCell<'w>,
			query_state: &'s QueryState<Q, F>,
		) -> Option<Q::Item<'w, 's>> {
			let (archetypes, entities) = unsafe { (&*world.world().archetypes, &world.world().entities) };
			// 1. Find the next archetype that matches the query: How?
			// 	  - Check the archetype's component types against the query's component types
			//    - If the archetype contains all the query's component types, it matches
			//    - If not, skip to the next archetype
			//    - If no more archetypes, return None
			while self.archetype_index < archetypes.len() as u32 {
				// we are on the beginning of the query, or finished processing a table, so skip to the next
				let (archetype_index, row) = match self.row_cursor.next() {
					None => {
						info!(
							target: "QueryIter",
							"Moving to next archetype, starting at index {}",
							self.archetype_index
						);
						self.archetype_index += 1;

						while self.archetype_index < archetypes.len() as u32 {
							let archetype = &archetypes[self.archetype_index as usize];
							if Q::matches(&query_state.state, &|id| archetype.table.contains([id])) {
								info!(
									target: "QueryIter",
									"Found matching Archetype({:x}) at index {}",
									archetype.hash,
									self.archetype_index
								);
								break;
							}

							self.archetype_index += 1;
						}

						if self.archetype_index >= archetypes.len() as u32 {
							return None;
						}

						let archetype_index = self.archetype_index;
						let entities = archetypes[archetype_index as usize].table.entities.as_slice();
						if entities.is_empty() {
							self.row_cursor = 0..0;
							continue;
						}

						*self = QueryCursor {
							archetype_index,
							fetcher: Some(unsafe { Q::create_fetcher(world, archetype_index, &query_state.state) }),
							entities,
							row_cursor: 0..archetypes[archetype_index as usize].len() as u32,
							_marker: PhantomData,
						};

						(
							archetype_index,
							// SAFETY: We already checked if we have entities above, since we have as much rows as entities
							unsafe { self.row_cursor.next().unwrap_unchecked() },
						)
					},
					Some(row) => (self.archetype_index, row),
				};

				let result = unsafe {
					Q::fetch(
						&query_state.state,
						match self.fetcher {
							Some(ref mut fetcher) => fetcher,
							None => return None,
						},
						&entities,
						archetypes[archetype_index as usize].table.entities[row as usize],
						row,
					)
				};

				return Some(result);
			}

			None
		}
	}

	impl<Q: QueryData, F: QueryFilter> Clone for QueryCursor<'_, '_, Q, F> {
		fn clone(&self) -> Self {
			Self {
				fetcher: self.fetcher.clone(),
				archetype_index: self.archetype_index,
				entities: self.entities,
				row_cursor: self.row_cursor.start..self.row_cursor.end,
				_marker: PhantomData,
			}
		}
	}

	pub struct QueryIter<'w, 's, Q: QueryData, F> {
		world: UnsafeWorldCell<'w>,
		query_state: &'s QueryState<Q, F>,
		// fetcher: Option<Q::Fetcher<'w, ArcheAllocator>>,
		cursor: QueryCursor<'w, 's, Q, F>,
	}

	impl<'w, 's, Q: QueryData, F> QueryIter<'w, 's, Q, F> {
		pub unsafe fn new(world: UnsafeWorldCell<'w>, query_state: &'s QueryState<Q, F>) -> Self {
			QueryIter {
				world,
				query_state,
				cursor: unsafe { QueryCursor::new(world, query_state) },
			}
		}
	}

	impl<'w, 's, Q: QueryData, F> Iterator for QueryIter<'w, 's, Q, F> {
		type Item = Q::Item<'w, 's>;

		// https://docs.rs/bevy_ecs/0.17.2/src/bevy_ecs/query/iter.rs.html#909
		// https://docs.rs/bevy_ecs/0.17.2/src/bevy_ecs/query/iter.rs.html#2360-2372
		fn next(&mut self) -> Option<Self::Item> {
			// SAFETY: `self.world` has permission to access the required components.
			// We are the only ones accessing `self.cursor`, so mutable aliasing cannot occur.
			unsafe { self.cursor.next(self.world, self.query_state) }
		}
	}

	pub struct QueryCombinationIter<'w, 's, Q: QueryData, F: QueryFilter, const K: usize> {
		world: UnsafeWorldCell<'w>,
		// tables: &'w [Table],
		entities: &'w EntityManager,
		archetypes: &'w [Archetype<ArchetypeAllocator>],
		query_state: &'s QueryState<Q, F>,
		cursors: [QueryCursor<'w, 's, Q, F>; K],
	}

	impl<'w, 's, Q: QueryData, F: QueryFilter, const K: usize> QueryCombinationIter<'w, 's, Q, F, K> {
		/// # Safety
		/// - `world` must have permission to access any of the components registered in `query_state`.
		/// - `world` must be the same one used to initialize `query_state`.
		pub(crate) unsafe fn new(
			world: UnsafeWorldCell<'w>,
			query_state: &'s QueryState<Q, F>,
			// last_run: Tick,
			// this_run: Tick,
		) -> Self {
			const { assert!(K != 0, "K should not equal to zero") };
			// Initialize array with cursors.
			// There is no FromIterator on arrays, so instead initialize it manually with MaybeUninit

			let mut array: MaybeUninit<[QueryCursor<'w, 's, Q, F>; K]> = MaybeUninit::uninit();
			let ptr = array.as_mut_ptr().cast::<QueryCursor<'w, 's, Q, F>>();
			for slot in (1..K).map(|offset| unsafe { ptr.add(offset) }) {
				unsafe { slot.write(unsafe { QueryCursor::new(world, query_state) }) };
				// slot.write(QueryIterationCursor::init_empty(world, query_state, last_run, this_run));
			}

			QueryCombinationIter {
				world,
				query_state,
				// SAFETY: We only access table data that has been registered in `query_state`.
				// tables: unsafe { &world.world(). },
				// tables: &[],
				entities: unsafe { &world.world().entities },
				archetypes: unsafe { &world.world().archetypes },
				cursors: unsafe { array.assume_init() },
			}
		}

		/// # Safety
		/// The lifetime here is not restrictive enough for Fetch with &mut access,
		/// as calling `fetch_next_aliased_unchecked` multiple times can produce multiple
		/// references to the same component, leading to unique reference aliasing.
		/// .
		/// It is always safe for shared access.
		#[inline]
		unsafe fn fetch_next_aliased_unchecked(&mut self) -> Option<[Q::Item<'w, 's>; K]> {
			// PERF: can speed up the following code using `cursor.remaining()` instead of `next_item.is_none()`
			// when D::IS_ARCHETYPAL && F::IS_ARCHETYPAL
			//
			// let `i` be the index of `c`, the last cursor in `self.cursors` that
			// returns `K-i` or more elements.
			// Make cursor in index `j` for all `j` in `[i, K)` a copy of `c` advanced `j-i+1` times.
			// If no such `c` exists, return `None`
			'outer: for i in (0..K).rev() {
				match unsafe { self.cursors[i].next(self.world, self.query_state) } {
					Some(_) => {
						for j in (i + 1)..K {
							self.cursors[j] = self.cursors[j - 1].clone();
							match unsafe { self.cursors[j].next(self.world, self.query_state) } {
								Some(_) => {},
								None if i > 0 => continue 'outer,
								None => return None,
							}
						}
						break;
					},
					None if i > 0 => continue,
					None => return None,
				}
			}

			let mut values = MaybeUninit::<[Q::Item<'w, 's>; K]>::uninit();

			let ptr = values.as_mut_ptr().cast::<Q::Item<'w, 's>>();
			for (offset, cursor) in self.cursors.iter_mut().enumerate() {
				unsafe {
					ptr.add(offset)
						.write(cursor.peek_last(self.entities, self.archetypes, self.query_state).unwrap())
				};
			}

			Some(unsafe { values.assume_init() })
		}

		/// Get next combination of queried components
		#[inline]
		pub fn fetch_next(&mut self) -> Option<[Q::Item<'_, 's>; K]> {
			// SAFETY: we are limiting the returned reference to self,
			// making sure this method cannot be called multiple times without getting rid
			// of any previously returned unique references first, thus preventing aliasing.
			unsafe { self.fetch_next_aliased_unchecked().map(|array| array.map(Q::shrink)) }
		}
	}

	pub trait ReadOnlyQueryData: QueryData {}

	// Iterator type is intentionally implemented only for read-only access.
	// Doing so for mutable references would be unsound, because calling `next`
	// multiple times would allow multiple owned references to the same data to exist.
	impl<'w, 's, D: ReadOnlyQueryData, F: QueryFilter, const K: usize> Iterator for QueryCombinationIter<'w, 's, D, F, K> {
		type Item = [D::Item<'w, 's>; K];

		#[inline]
		fn next(&mut self) -> Option<Self::Item> {
			// Safety: it is safe to alias for ReadOnlyWorldQuery
			unsafe { QueryCombinationIter::fetch_next_aliased_unchecked(self) }
		}

		fn size_hint(&self) -> (usize, Option<usize>) {
			// binomial coefficient: (n ; k) = n! / k!(n-k)! = (n*n-1*...*n-k+1) / k!
			// See https://en.wikipedia.org/wiki/Binomial_coefficient
			// See https://blog.plover.com/math/choose.html for implementation
			// It was chosen to reduce overflow potential.
			fn choose(n: usize, k: usize) -> Option<usize> {
				if k > n || n == 0 {
					return Some(0);
				}
				let k = k.min(n - k);
				let ks = 1..=k;
				let ns = (n - k + 1..=n).rev();
				ks.zip(ns).try_fold(1_usize, |acc, (k, n)| Some(acc.checked_mul(n)? / k))
			}
			// sum_i=0..k choose(cursors[i].remaining, k-i)
			let max_combinations = self.cursors.iter().enumerate().try_fold(0, |acc, (i, cursor)| {
				let n = cursor.max_remaining(self.entities, self.archetypes, self.query_state);
				Some(acc + choose(n as usize, K - i)?)
			});

			let archetype_query = F::IS_ARCHETYPAL;
			let known_max = max_combinations.unwrap_or(usize::MAX);
			let min_combinations = if archetype_query { known_max } else { 0 };
			(min_combinations, max_combinations)
		}
	}

	impl<'w, 's, D: QueryData, F: QueryFilter> ExactSizeIterator for QueryIter<'w, 's, D, F>
	// where
	// 	F: ArchetypeFilter,
	{
		fn len(&self) -> usize { self.size_hint().0 }
	}

	// This is correct as [`QueryCombinationIter`] always returns `None` once exhausted.
	// impl<'w, 's, D: ReadOnlyQueryData, F: QueryFilter, const K: usize> FusedIterator
	//     for QueryCombinationIter<'w, 's, D, F, K>
	// {
	// }

	impl<'w, 's, D: QueryData, F: QueryFilter, const K: usize> Debug for QueryCombinationIter<'w, 's, D, F, K> {
		fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result { f.debug_struct("QueryCombinationIter").finish() }
	}

	// https://docs.rs/bevy_ecs/0.17.2/src/bevy_ecs/query/builder.rs.html
	pub struct QueryBuilder<'w, Q = (), F = ()> {
		world: &'w mut World,
		marker: PhantomData<(Q, F)>,
	}

	impl<'w, Q, F> QueryBuilder<'w, Q, F> {
		pub fn new(world: &'w mut World) -> Self {
			Self {
				world,
				marker: PhantomData,
			}
		}
	}

	impl<'w, Q: QueryData, F> QueryBuilder<'w, Q, F> {
		pub fn with<Q2: QueryData>(self) -> QueryBuilder<'w, Q2, F> {
			QueryBuilder {
				world: self.world,
				marker: PhantomData,
			}
		}

		pub fn build(self) -> QueryState<Q, F>
		where
			Q: QueryData,
		{
			QueryState {
				state: Q::create_state(self.world),
				marker: PhantomData,
			}
		}
	}

	// https://docs.rs/bevy_ecs/0.17.2/src/bevy_ecs/query/state.rs.html#67
	pub struct QueryState<Q: QueryData, F> {
		state: Q::State,
		marker: PhantomData<(Q, F)>,
	}

	impl<Q: QueryData, F> QueryState<Q, F> {
		pub fn new(world: &mut World) -> Self {
			Self {
				state: Q::create_state(world),
				marker: PhantomData,
			}
		}

		pub fn as_nop(&self) -> &QueryState<NopQuery<Q>, F> {
			// SAFETY: `NopWorldQuery` doesn't have any accesses and defers to `Q` for table/archetype matching
			// so the state layout is identical.
			unsafe { core::mem::transmute::<&QueryState<Q, F>, &QueryState<NopQuery<Q>, F>>(self) }
		}

		pub fn count<'w, 's>(&'s self, world: &'w mut World) -> usize
		where
			Q: 'w,
		{
			let iter = self.as_nop().iter(world);
			// match F::IS_ARCHETYPAL {
			// 	// For archetypal queries, the `size_hint()` is exact,
			// 	// and we can get the count from the archetype and table counts.
			// 	true => iter.size_hint().0,
			// 	// If we have non-archetypal filters, we have to check each entity.
			// 	false => iter.count(),
			// }
			iter.count()
		}

		pub fn single<'w, 's>(&'s self, world: &'w mut World) -> Q::Item<'w, 's>
		where
			Q: 'w,
		{
			let mut iter = self.iter(world);
			let item = iter
				.next()
				.expect("Query::single() expected exactly one result, but found none.");
			match iter.next() {
				Some(_) => {
					panic!("Query::single() expected exactly one result, but found multiple.");
				},
				None => item,
			}
		}

		pub fn iter<'w, 's>(&'s self, world: &'w mut World) -> QueryIter<'w, 's, Q, F> {
			// let fetcher = unsafe { Q::create_fetcher(self.world, &self.state.state) };
			info!("Query: Created iterator");
			info!("World has {} entities", world.entities.len());
			info!("World has {} archetypes", world.archetypes.len());

			unsafe { QueryIter::new(UnsafeWorldCell::mutable(world), self) }
		}
	}

	pub unsafe trait QueryData {
		type State: Send + Sync;
		type Fetcher<'w, A: Allocator + 'w>: Clone;
		type Item<'w, 's>;

		fn create_state(world: &mut World) -> Self::State;

		unsafe fn create_fetcher<'w, 's, A: Allocator + 'w>(
			world: UnsafeWorldCell<'w>,
			archetype_index: u32,
			state: &'s Self::State,
		) -> Self::Fetcher<'w, A>;

		fn matches(state: &Self::State, contains_id: &impl Fn(ComponentId) -> bool) -> bool;

		/// This function manually implements subtyping for the query items.
		fn shrink<'wlong: 'wshort, 'wshort, 's>(item: Self::Item<'wlong, 's>) -> Self::Item<'wshort, 's>;

		unsafe fn fetch<'w, 's, A: Allocator>(
			state: &'s Self::State,
			fetcher: &mut Self::Fetcher<'w, A>,
			entities: &EntityManager,
			entity: Entity,
			table_row: u32,
		) -> Self::Item<'w, 's>;
	}

	unsafe impl<T: ?Sized> QueryData for PhantomData<T> {
		type Item<'w, 's> = ();
		type Fetcher<'w, A: Allocator + 'w> = ();
		type State = ();

		fn create_state(_world: &mut World) -> Self::State {}

		unsafe fn create_fetcher<'w, 's, A: Allocator + 'w>(
			world: UnsafeWorldCell<'w>,
			archetype_index: u32,
			state: &'s Self::State,
		) -> Self::Fetcher<'w, A> {
		}

		fn matches(_state: &Self::State, _contains_id: &impl Fn(ComponentId) -> bool) -> bool { true }

		fn shrink<'wlong: 'wshort, 'wshort, 's>(item: Self::Item<'wlong, 's>) -> Self::Item<'wshort, 's> { () }

		unsafe fn fetch<'w, 's, A: Allocator + 'w>(
			_state: &'s Self::State,
			_fetcher: &mut Self::Fetcher<'w, A>,
			_entities: &EntityManager,
			_entity: Entity,
			_table_row: u32,
		) -> Self::Item<'w, 's> {
		}
	}

	// https://docs.rs/bevy_ecs/0.17.2/src/bevy_ecs/query/fetch.rs.html#1586
	unsafe impl<C: Component> QueryData for &C {
		type State = (); // TODO: When we allow for dynamic component types, this should be ComponentId
		type Fetcher<'w, A: Allocator + 'w> = &'w [C];
		// type Fetcher<'w, A: Allocator + 'w> = &'w Archetype<A>;
		type Item<'w, 's> = &'w C;

		fn create_state(_world: &mut World) -> Self::State {}

		unsafe fn create_fetcher<'w, 's, A: Allocator + 'w>(
			world: UnsafeWorldCell<'w>,
			archetype_index: u32,
			_state: &'s Self::State,
		) -> Self::Fetcher<'w, A> {
			let archetype = &unsafe { world.world() }.archetypes[archetype_index as usize];
			archetype.table.column_data_for().unwrap()
		}

		fn matches(_state: &Self::State, contains_id: &impl Fn(ComponentId) -> bool) -> bool {
			contains_id(C::type_id())
		}

		fn shrink<'wlong: 'wshort, 'wshort, 's>(item: Self::Item<'wlong, 's>) -> Self::Item<'wshort, 's> { item }

		unsafe fn fetch<'w, 's, A: Allocator + 'w>(
			_state: &'s Self::State,
			fetcher: &mut Self::Fetcher<'w, A>,
			_entities: &EntityManager,
			_entity: Entity,
			table_row: u32,
		) -> Self::Item<'w, 's> {
			&fetcher[table_row as usize]
		}
	}

	pub struct MutFetcher<'w, C> {
		#[cfg(not(debug_assertions))]
		data: NonNull<C>,
		#[cfg(debug_assertions)]
		data: NonNull<[C]>,
		_marker: PhantomData<&'w mut [C]>,
	}

	impl<'w, C: Component> MutFetcher<'w, C> {
		pub const fn new(data: &'w mut [C]) -> Self {
			Self {
				#[cfg(not(debug_assertions))]
				data: NonNull::from_mut(data).cast(),
				#[cfg(debug_assertions)]
				data: NonNull::from_mut(data),
				_marker: PhantomData,
			}
		}
	}

	impl<'w, C: Component> MutFetcher<'w, C> {
		#[cfg(not(debug_assertions))]
		unsafe fn get_mut_unchecked(&mut self, index: usize) -> &'w mut C { self.data.add(index).as_mut() }

		#[cfg(debug_assertions)]
		unsafe fn get_mut_unchecked(&mut self, index: usize) -> &'w mut C {
			unsafe { self.data.as_mut().get_unchecked_mut(index) }
		}
	}

	impl<'w, C: Component> Clone for MutFetcher<'w, C> {
		fn clone(&self) -> Self {
			Self {
				data: self.data,
				_marker: PhantomData,
			}
		}
	}

	// https://docs.rs/bevy_ecs/0.17.2/src/bevy_ecs/query/fetch.rs.html#1873
	unsafe impl<'world, C: Component> QueryData for &'world mut C {
		type State = (); // TODO: When we allow for dynamic component types, this should be ComponentId
		type Item<'w, 's> = &'w mut C;
		type Fetcher<'w, A: Allocator + 'w> = MutFetcher<'w, C>;

		fn create_state(_world: &mut World) -> Self::State {}

		unsafe fn create_fetcher<'w, 's, A: Allocator + 'w>(
			world: UnsafeWorldCell<'w>,
			archetype_index: u32,
			_state: &'s Self::State,
		) -> Self::Fetcher<'w, A> {
			let archetype = &mut unsafe { world.world_mut() }.archetypes[archetype_index as usize];
			MutFetcher::new(archetype.table.column_data_mut_for().unwrap())
		}

		fn matches(_state: &Self::State, contains_id: &impl Fn(ComponentId) -> bool) -> bool {
			contains_id(C::type_id())
		}

		fn shrink<'wlong: 'wshort, 'wshort, 's>(item: Self::Item<'wlong, 's>) -> Self::Item<'wshort, 's> { item }

		unsafe fn fetch<'w, 's, A: Allocator + 'w>(
			_state: &'s Self::State,
			fetcher: &mut Self::Fetcher<'w, A>,
			_entities: &EntityManager,
			_entity: Entity,
			table_row: u32,
		) -> Self::Item<'w, 's> {
			unsafe { fetcher.get_mut_unchecked(table_row as usize) }
		}
	}

	unsafe impl QueryData for Entity {
		type State = ();
		type Fetcher<'w, A: Allocator + 'w> = &'w [Entity];
		type Item<'w, 's> = Entity;

		fn create_state(_world: &mut World) -> Self::State {}

		unsafe fn create_fetcher<'w, 's, A: Allocator + 'w>(
			world: UnsafeWorldCell<'w>,
			archetype_index: u32,
			_state: &'s Self::State,
		) -> Self::Fetcher<'w, A> {
			let archetype = &unsafe { world.world() }.archetypes[archetype_index as usize];
			archetype.table.entities.as_slice()
		}

		fn matches(_state: &Self::State, _contains_id: &impl Fn(ComponentId) -> bool) -> bool { true }

		fn shrink<'wlong: 'wshort, 'wshort, 's>(item: Self::Item<'wlong, 's>) -> Self::Item<'wshort, 's> { item }

		unsafe fn fetch<'w, 's, A: Allocator + 'w>(
			_state: &'s Self::State,
			fetcher: &mut Self::Fetcher<'w, A>,
			_entities: &EntityManager,
			_entity: Entity,
			table_row: u32,
		) -> Self::Item<'w, 's> {
			fetcher[table_row as usize]
		}
	}

	// https://docs.rs/bevy_ecs/0.17.2/src/bevy_ecs/query/fetch.rs.html#2265
	// SAFETY: defers to soundness of `T: WorldQuery` impl
	unsafe impl<T: QueryData + 'static> QueryData for Option<T> {
		type Item<'w, 's> = Option<T::Item<'w, 's>>;
		type Fetcher<'w, A: Allocator + 'w> = T::Fetcher<'w, A>;
		type State = T::State;

		fn create_state(world: &mut World) -> Self::State { T::create_state(world) }

		unsafe fn create_fetcher<'w, 's, A: Allocator + 'w>(
			world: UnsafeWorldCell<'w>,
			archetype_index: u32,
			state: &'s Self::State,
		) -> Self::Fetcher<'w, A> {
			unsafe { T::create_fetcher::<A>(world, archetype_index, state) }
		}

		fn matches(_state: &Self::State, _contains_id: &impl Fn(ComponentId) -> bool) -> bool { true }

		fn shrink<'wlong: 'wshort, 'wshort, 's>(item: Self::Item<'wlong, 's>) -> Self::Item<'wshort, 's> {
			match item {
				Some(inner) => Some(T::shrink::<'wlong, 'wshort, 's>(inner)),
				None => None,
			}
		}

		unsafe fn fetch<'w, 's, A: Allocator>(
			state: &'s Self::State,
			fetcher: &mut Self::Fetcher<'w, A>,
			entities: &EntityManager,
			entity: Entity,
			table_row: u32,
		) -> Self::Item<'w, 's> {
			// TODO: fix contains_id check it works because we are using TypeId, but it should use ComponentId
			match T::matches(state, &|id| id == TypeId::of::<T>()) {
				true => Some(unsafe { T::fetch(state, fetcher, entities, entity, table_row) }),
				false => None,
			}
		}
	}

	pub(crate) struct NopQuery<D: QueryData>(PhantomData<D>);

	unsafe impl<D: QueryData> QueryData for NopQuery<D> {
		type State = D::State;
		type Fetcher<'w, A: Allocator + 'w> = ();
		type Item<'w, 's> = ();

		fn create_state(world: &mut World) -> Self::State { D::create_state(world) }

		unsafe fn create_fetcher<'w, 's, A: Allocator + 'w>(
			_world: UnsafeWorldCell<'w>,
			_archetype_index: u32,
			_state: &'s Self::State,
		) -> Self::Fetcher<'w, A> {
		}

		fn matches(state: &Self::State, contains_id: &impl Fn(ComponentId) -> bool) -> bool {
			D::matches(state, contains_id)
		}

		fn shrink<'wlong: 'wshort, 'wshort, 's>(item: Self::Item<'wlong, 's>) -> Self::Item<'wshort, 's> { () }

		unsafe fn fetch<'w, 's, A: Allocator + 'w>(
			_state: &'s Self::State,
			_fetcher: &mut Self::Fetcher<'w, A>,
			_entities: &EntityManager,
			_entity: Entity,
			_table_row: u32,
		) -> Self::Item<'w, 's> {
		}
	}

	macro_rules! impl_system_query_data {
        ($(#[$meta:meta])* $(($D:ident, $name:ident, $fetcher:ident)),*) => {
            $(#[$meta])*
            unsafe impl<$($D: QueryData),*> QueryData for ($($D,)*) {
                type State = ($($D::State,)*);
				type Fetcher<'w, A: Allocator + 'w> = ($($D::Fetcher<'w, A>,)*);
                type Item<'w, 's> = ($($D::Item<'w, 's>,)*);

                fn create_state(world: &mut World) -> Self::State { ($($D::create_state(world),)*) }

				unsafe fn create_fetcher<'w, 's, A: Allocator + 'w>(
					world: UnsafeWorldCell<'w>,
					archetype_index: u32,
					state: &'s Self::State,
				) -> Self::Fetcher<'w, A> {
					let ($($name,)*) = state;
					($(unsafe { $D::create_fetcher::<A>(world, archetype_index, $name) },)*)
				}

				fn matches(state: &Self::State, contains_id: &impl Fn(ComponentId) -> bool) -> bool {
					let ($($name,)*) = state;
					$($D::matches($name, contains_id))&&*
				}

				fn shrink<'wlong: 'wshort, 'wshort, 's>(item: Self::Item<'wlong, 's>) -> Self::Item<'wshort, 's> {
					let ($($name,)*) = item;
					($( $D::shrink::< 'wlong, 'wshort, 's>($name) ,)*)
				}

                unsafe fn fetch<'w, 's, A: Allocator + 'w>(
                    state: &'s Self::State,
                    fetcher: &mut Self::Fetcher<'w, A>,
					entities: &EntityManager,
                    entity: Entity,
                    table_row: u32,
                ) -> Self::Item<'w, 's> {
                    let ($($name,)*) = state;
					let ($($fetcher,)*) = fetcher;
                    ($(unsafe { $D::fetch($name, $fetcher, entities, entity, table_row) },)*)
                }
            }
        };
    }

	all_tuples!(
		#[doc(fake_variadic)]
		impl_system_query_data,
		1,
		15,
		C,
		c,
		f
	);

	pub mod filter {
		use variadics_please::all_tuples;

		use super::QueryFilter;
		pub struct With<T>(std::marker::PhantomData<T>);
		impl<T> QueryFilter for With<T> {}

		pub struct Without<T>(std::marker::PhantomData<T>);
		impl<T> QueryFilter for Without<T> {}

		pub struct Any<T>(std::marker::PhantomData<T>);

		macro_rules! impl_tuple_query_filter {
			($(#[$meta:meta])* $(($name: ident, $state: ident)),*) => {
				#[expect(
					clippy::allow_attributes,
					reason = "This is a tuple-related macro; as such the lints below may not always apply."
				)]
				#[allow(
					non_snake_case,
					reason = "The names of some variables are provided by the macro's caller, not by us."
				)]
				#[allow(
					unused_variables,
					reason = "Zero-length tuples won't use any of the parameters."
				)]
				$(#[$meta])*
				// SAFETY: This only performs access that subqueries perform, and they impl `QueryFilter` and so perform no mutable access.
				impl<$($name: QueryFilter),*> QueryFilter for Any<($($name,)*)> {
					// const IS_ARCHETYPAL: bool = true $(&& $filter::IS_ARCHETYPAL)*;

					// #[inline(always)]
					// unsafe fn filter_fetch(
					// 	state: &Self::State,
					// 	fetch: &mut Self::Fetch<'_>,
					// 	entity: Entity,
					// 	table_row: TableRow
					// ) -> bool {
					// 	let ($($state,)*) = state;
					// 	let ($($filter,)*) = fetch;
					// 	// SAFETY: The invariants are upheld by the caller.
					// 	false $(|| ($filter.matches && unsafe { $filter::filter_fetch($state, &mut $filter.fetch, entity, table_row) }))*
					// }
				}


				#[expect(
					clippy::allow_attributes,
					reason = "This is a tuple-related macro; as such the lints below may not always apply."
				)]
				#[allow(
					non_snake_case,
					reason = "The names of some variables are provided by the macro's caller, not by us."
				)]
				#[allow(
					unused_variables,
					reason = "Zero-length tuples won't use any of the parameters."
				)]
				$(#[$meta])*
				// SAFETY: This only performs access that subqueries perform, and they impl `QueryFilter` and so perform no mutable access.
				impl<$($name: QueryFilter),*> QueryFilter for ($($name,)*) {
					// const IS_ARCHETYPAL: bool = true $(&& $name::IS_ARCHETYPAL)*;

					// #[inline(always)]
					// unsafe fn filter_fetch(
					// 	state: &Self::State,
					// 	fetch: &mut Self::Fetch<'_>,
					// 	entity: Entity,
					// 	table_row: TableRow
					// ) -> bool {
					// 	let ($($state,)*) = state;
					// 	let ($($name,)*) = fetch;
					// 	// SAFETY: The invariants are upheld by the caller.
					// 	true $(&& unsafe { $name::filter_fetch($state, $name, entity, table_row) })*
					// }
				}

			};
		}

		all_tuples!(
			#[doc(fake_variadic)]
			impl_tuple_query_filter,
			0,
			15,
			F,
			S
		);
		// all_tuples!(
		// 	#[doc(fake_variadic)]
		// 	impl_any_query_filter,
		// 	0,
		// 	15,
		// 	F,
		// 	S
		// );
	}
}

pub mod storage {
	use saga_core::{alloc::Layout, cell::RefCell, ptr::NonNull};

	use saga_alloc::{AllocError, Allocator, Global, boxed::Box, handle_alloc_error};
	use saga_core::scope_guard::ScopeGuard;

	use super::{LocalResource, Resource, world::ComponentDescriptor};

	// https://docs.rs/bevy_ecs/0.17.2/src/bevy_ecs/storage/resource.rs.html
	/// The type-erased backing storage and metadata for a single resource within a [`World`].
	///
	/// If `SEND` is false, values of this type will panic if dropped from a different thread.
	///
	/// [`World`]: crate::world::World
	pub struct RawResourceContainer<const SEND: bool> {
		data: NonNull<u8>,
		// #[cfg_attr(
		// 	not(feature = "std"),
		// 	expect(dead_code, reason = "currently only used with the std feature")
		// )]
		#[cfg(feature = "std")]
		thread_id: Option<std::thread::ThreadId>,
		#[cfg(debug_assertions)]
		layout: Layout,
	}

	impl<const SEND: bool> Drop for RawResourceContainer<SEND> {
		fn drop(&mut self) {
			#[cfg(feature = "std")]
			if std::thread::panicking() {
				return;
			}

			if cfg!(debug_assertions) {
				panic!(
					"Wrap in ManuallyDrop!!. RawResourceContainer should be explicitly dropped using `unsafe fn drop`"
				);
			}
		}
	}

	impl<const SEND: bool> RawResourceContainer<SEND> {
		pub fn is_send(&self) -> bool { SEND }

		/// Replaces the resource contained within this container with the given new resource, returning the old resource.
		///
		/// # Safety
		/// - The caller must ensure that the `desc` matches the actual type of the resource contained within this container.
		/// - The caller must ensure that no other references to the resource exist while this function is called.
		/// - If `SEND` is false, the caller must ensure that this function is
		///   called from the same thread that created the container.
		/// - The caller must ensure that the resource has not already been dropped and is valid.
		pub unsafe fn replace_unchecked<T>(&mut self, desc: &ComponentDescriptor, new_data: T) {
			self.debug_assert_type::<T>();
			self.validate_access(&desc.name);

			if let Some(drop) = desc.drop {
				unsafe { drop(self.data.cast::<()>()) };
			}

			unsafe { self.data.cast::<T>().write(new_data) };
		}

		/// Replaces the resource contained within this container with the given new resource, returning the old resource.
		///
		/// # Safety
		/// - The caller must ensure that the `desc` matches the actual type of the resource contained within this container.
		/// - The caller must ensure that no other references to the resource exist while this function is called.
		/// - If `SEND` is false, the caller must ensure that this function is
		///   called from the same thread that created the container.
		/// - The caller must ensure that the resource has not already been dropped and is valid.
		pub unsafe fn replace_dynamic_unchecked(&mut self, desc: &ComponentDescriptor, new_data: NonNull<u8>) {
			#[cfg(debug_assertions)]
			debug_assert_eq!(self.layout, desc.layout, "Resource type mismatch");

			self.validate_access(&desc.name);

			if let Some(drop) = desc.drop {
				// This closure will run in case `drop()` panics,
				// which ensures that `value` does not get forgotten.
				let on_unwind = ScopeGuard::new((), |_| unsafe { drop(new_data.cast::<()>()) });

				unsafe { drop(self.data.cast::<()>()) };

				// If the above code does not panic, make sure that `value` doesn't get dropped.
				core::mem::forget(on_unwind);
			}

			unsafe { self.data.copy_from_nonoverlapping(new_data, desc.layout.size()) };
		}

		/// Drops the resource contained within this container, deallocating its memory using the given allocator.
		///
		/// # Safety
		/// - The caller must ensure that the `desc` matches the actual type of the resource contained within this container.
		/// - The caller must ensure that no other references to the resource exist while this function is called.
		/// - The caller must ensure that the allocator is the same one that was used to allocate the resource.
		/// - After calling this function, the container must not be used again - this is effectively a manual drop.
		/// - If `SEND` is false, the caller must ensure that this function is
		///   called from the same thread that created the container.
		/// - The caller must ensure that the resource has not already been dropped.
		pub unsafe fn drop_unchecked(&mut self, desc: &ComponentDescriptor, allocator: impl Allocator) {
			#[cfg(debug_assertions)]
			debug_assert_eq!(self.layout, desc.layout, "Resource type mismatch");

			// For Non Send resources we need to validate that correct thread
			// is dropping the resource. This validation is not needed in case
			// of SEND resources. Or if there is no data.
			if !SEND {
				// If this thread is already panicking, panicking again will cause
				// the entire process to abort. In this case we choose to avoid
				// dropping or checking this altogether and just leak the column.
				#[cfg(feature = "std")]
				if std::thread::panicking() {
					return;
				}

				self.validate_access(&desc.name);
			}

			if let Some(drop) = desc.drop {
				unsafe { drop(self.data.cast::<()>()) };
			}

			unsafe { allocator.deallocate(self.data, desc.layout) };
		}

		fn debug_assert_type<R>(&self) {
			#[cfg(debug_assertions)]
			debug_assert_eq!(self.layout, Layout::new::<R>(), "Resource type mismatch");
		}

		#[inline]
		fn validate_access(&self, type_name: &str) {
			if !SEND {
				#[cfg(feature = "std")]
				if self.thread_id != Some(std::thread::current().id()) {
					// Panic in tests, as testing for aborting is nearly impossible
					panic!(
						"Attempted to access or drop non-send resource {} from thread {:?} on a thread {:?}. This is not allowed. Aborting.",
						type_name,
						self.thread_id,
						std::thread::current().id()
					);
				}

				// TODO: Handle no_std non-send.
				// Currently, no_std is single-threaded only, so this is safe to ignore.
				// To support no_std multithreading, an alternative will be required.
				// Remove the #[expect] attribute above when this is addressed.
			}
		}
	}

	impl RawResourceContainer<true> {
		pub fn new<R: Resource>(resource: R) -> Self {
			match Self::new_in(resource, Global) {
				Ok(container) => container,
				_ => handle_alloc_error(Layout::new::<R>()),
			}
		}

		pub fn new_in<R: Resource>(resource: R, alloc: impl Allocator) -> Result<Self, AllocError> {
			Ok(Self {
				data: {
					let ptr = alloc.allocate(Layout::new::<R>())?;
					unsafe { ptr.as_ptr().cast::<R>().write(resource) };
					ptr.cast::<u8>()
				},
				#[cfg(feature = "std")]
				thread_id: None,
				#[cfg(debug_assertions)]
				layout: Layout::new::<R>(),
			})
		}

		pub fn get<'w, R: Resource>(&self) -> &'w R {
			self.debug_assert_type::<R>();
			unsafe { self.data.cast::<R>().as_ref() }
		}

		pub fn get_mut<'w, R: Resource>(&mut self) -> &'w mut R {
			self.debug_assert_type::<R>();
			unsafe { self.data.cast::<R>().as_mut() }
			// unsafe { self.data.cast::<RefCell<R>>().as_mut() }.get_mut()
		}
	}

	impl RawResourceContainer<false> {
		pub fn new_local<R: LocalResource>(resource: R) -> Self {
			match Self::new_local_in(resource, Global) {
				Ok(container) => container,
				_ => handle_alloc_error(Layout::new::<R>()),
			}
		}

		pub fn new_local_in<R: LocalResource>(resource: R, alloc: impl Allocator) -> Result<Self, AllocError> {
			Ok(Self {
				data: {
					let ptr = alloc.allocate(Layout::new::<R>())?;
					unsafe { ptr.as_ptr().cast::<R>().write(resource) };
					ptr.cast::<u8>()
				},
				#[cfg(feature = "std")]
				thread_id: Some(std::thread::current().id()),
				#[cfg(debug_assertions)]
				layout: Layout::new::<R>(),
			})
		}

		pub fn borrow<'w, R>(&self) -> core::cell::Ref<'w, R> {
			self.debug_assert_type::<R>();
			unsafe { self.data.cast::<RefCell<R>>().as_ref() }.borrow()
		}

		pub fn borrow_mut<'w, R>(&self) -> core::cell::RefMut<'w, R> {
			self.debug_assert_type::<R>();
			unsafe { self.data.cast::<RefCell<R>>().as_ref() }.borrow_mut()
		}

		pub fn get_mut<'w, R>(&mut self) -> &'w mut R {
			self.debug_assert_type::<R>();
			unsafe { self.data.cast::<RefCell<R>>().as_mut() }.get_mut()
		}
	}
}

pub mod error {

	use saga_core::{convert::Infallible, fmt};

	use saga_alloc::boxed::Box;

	use super::{DebugName, World, world::Command};

	/// Takes a [`Command`] that potentially returns a Result and uses a given error handler function to convert it into
	/// a [`Command`] that internally handles an error if it occurs and returns `()`.
	pub trait HandleError<Out = ()>: Send + 'static {
		/// Takes a [`Command`] that returns a Result and uses a given error handler function to convert it into
		/// a [`Command`] that internally handles an error if it occurs and returns `()`.
		fn handle_error_with(self, error_handler: ErrorHandler) -> impl Command;
		/// Takes a [`Command`] that returns a Result and uses the default error handler function to convert it into
		/// a [`Command`] that internally handles an error if it occurs and returns `()`.
		fn handle_error(self) -> impl Command;
		/// Takes a [`Command`] that returns a Result and ignores any error that occurs.
		fn ignore_error(self) -> impl Command;
	}

	impl<C, T, E> HandleError<Result<T, E>> for C
	where
		C: Command<Result<T, E>>,
		E: Into<AnyError>,
	{
		fn handle_error_with(self, error_handler: ErrorHandler) -> impl Command {
			move |world: &mut World| match self.apply(world) {
				Ok(_) => {},
				Err(err) => (error_handler)(
					err.into(),
					ErrorContext::Command {
						name: DebugName::type_name::<C>(),
					},
				),
			}
		}

		fn handle_error(self) -> impl Command {
			move |world: &mut World| match self.apply(world) {
				Ok(_) => {},
				Err(err) => world.default_error_handler()(
					err.into(),
					ErrorContext::Command {
						name: DebugName::type_name::<C>(),
					},
				),
			}
		}

		fn ignore_error(self) -> impl Command {
			move |world: &mut World| {
				let _ = self.apply(world);
			}
		}
	}

	impl<C> HandleError<Infallible> for C
	where
		C: Command<Infallible>,
	{
		fn handle_error_with(self, _error_handler: fn(AnyError, ErrorContext)) -> impl Command {
			move |world: &mut World| {
				self.apply(world);
			}
		}

		#[inline]
		fn handle_error(self) -> impl Command {
			move |world: &mut World| {
				self.apply(world);
			}
		}

		#[inline]
		fn ignore_error(self) -> impl Command {
			move |world: &mut World| {
				self.apply(world);
			}
		}
	}

	impl<C> HandleError for C
	where
		C: Command,
	{
		#[inline]
		fn handle_error_with(self, _error_handler: fn(AnyError, ErrorContext)) -> impl Command { self }
		#[inline]
		fn handle_error(self) -> impl Command { self }
		#[inline]
		fn ignore_error(self) -> impl Command { self }
	}

	pub type AnyError = Box<dyn core::error::Error + Send + Sync>;

	pub type ErrorHandler = fn(AnyError, ErrorContext);

	#[derive(Debug, PartialEq, Eq, Clone)]
	pub enum ErrorContext {
		/// The error occurred in a command.
		Command {
			/// The name of the command that failed.
			name: DebugName,
		},
	}

	impl fmt::Display for ErrorContext {
		fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
			match self {
				ErrorContext::Command { name } => write!(f, "Command({})", name),
			}
		}
	}

	mod fn_ret {
		/// A helper trait for naming the ! type.
		#[doc(hidden)]
		pub trait FnRet {
			/// The return type of the function.
			type Output;
		}

		/// This blanket implementation allows us to name the never type,
		/// by using the associated type of this trait for `fn() -> !`.
		impl<R> FnRet for fn() -> R {
			type Output = R;
		}
	}

	/// A hacky type alias for the `!` (never) type.
	///
	/// This knowingly opts out of rustc's stability guarantees.
	/// Read the module documentation carefully before using this!
	pub type Never = <fn() -> ! as fn_ret::FnRet>::Output;

	// static_assertions::assert_type_eq_all!(Never, Infallible);
}

mod debug_name {

	#[cfg(any(feature = "debug", test, debug_assertions))]
	use saga_core::any::type_name;
	use saga_core::{fmt, ops::Deref};
	use saga_alloc::{Allocator, borrow::Cow};

	const FEATURE_DISABLED: &str = "Enable the debug feature to see the name";

	/// Wrapper to help debugging ECS issues. This is used to display the names of systems, components, ...
	///
	/// * If the `debug` feature or any of `test` or `debug_assertions` is enabled, the actual name will be used
	/// * If it is disabled, a string mentioning the disabled feature will be used
	#[derive(Debug, PartialEq, Eq)]
	pub struct DebugName<A: Allocator = saga_alloc::Global> {
		#[cfg(any(feature = "debug", test, debug_assertions))]
		name: Cow<'static, str, A>,
	}

	impl DebugName {
		#[cfg_attr(
			not(feature = "debug"),
			expect(
				unused_variables,
				reason = "The value will be ignored if the `debug` feature is not enabled"
			)
		)]
		pub const fn borrowed(value: &'static str) -> Self {
			DebugName {
				#[cfg(any(feature = "debug", test, debug_assertions))]
				name: Cow::Borrowed(value),
			}
		}

		#[cfg_attr(
			not(feature = "debug"),
			expect(
				unused_variables,
				reason = "The value will be ignored if the `debug` feature is not enabled"
			)
		)]
		pub fn owned(value: String) -> Self {
			DebugName {
				#[cfg(any(feature = "debug", test, debug_assertions))]
				// name: Cow::Owned(saga_alloc::string::String::from(value)),
				name: Cow::Borrowed(FEATURE_DISABLED),
			}
		}

		/// Create a new `DebugName` from a type by using its [`core::any::type_name`]
		///
		/// The value will be ignored if the `debug` feature is not enabled
		pub fn type_name<T>() -> Self {
			DebugName {
				#[cfg(any(feature = "debug", test, debug_assertions))]
				name: Cow::Borrowed(type_name::<T>()),
			}
		}
	}

	impl<A: Allocator> DebugName<A> {
		#[cfg_attr(
			not(feature = "debug"),
			expect(
				unused_variables,
				reason = "The value will be ignored if the `debug` feature is not enabled"
			)
		)]
		pub fn owned_in(value: saga_alloc::string::String<A>) -> Self {
			DebugName {
				#[cfg(any(feature = "debug", test, debug_assertions))]
				name: Cow::Owned(value),
			}
		}
	}

	impl<A: Allocator> Deref for DebugName<A> {
		type Target = str;

		fn deref(&self) -> &Self::Target {
			#[cfg(any(feature = "debug", test, debug_assertions))]
			return &self.name;
			#[cfg(not(any(feature = "debug", test, debug_assertions)))]
			return FEATURE_DISABLED;
		}
	}

	impl fmt::Display for DebugName {
		fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
			#[cfg(any(feature = "debug", test, debug_assertions))]
			f.write_str(self.name.as_ref())?;
			#[cfg(not(any(feature = "debug", test, debug_assertions)))]
			f.write_str(FEATURE_DISABLED)?;

			Ok(())
		}
	}

	impl<A: Allocator + Default> Clone for DebugName<A> {
		fn clone(&self) -> Self {
			DebugName {
				#[cfg(any(feature = "debug", test, debug_assertions))]
				name: self.name.clone(),
			}
		}
	}
}

/// [`BuildHasher`] for types that already contain a high-quality hash.
#[derive(Clone, Default)]
pub struct NoOpHash;

impl BuildHasher for NoOpHash {
	type Hasher = NoOpHasher;

	fn build_hasher(&self) -> Self::Hasher { NoOpHasher(0) }
}

#[doc(hidden)]
pub struct NoOpHasher(u64);

// This is for types that already contain a high-quality hash and want to skip
// re-hashing that hash.
impl Hasher for NoOpHasher {
	fn finish(&self) -> u64 { self.0 }

	fn write(&mut self, bytes: &[u8]) {
		// This should never be called by consumers. Prefer to call `write_u64` instead.
		// Don't break applications (slower fallback, just check in test):
		self.0 = bytes.iter().fold(self.0, |hash, b| hash.rotate_left(8).wrapping_add(*b as u64));
	}

	#[inline]
	fn write_u64(&mut self, i: u64) { self.0 = i; }
}

/// Checks if the sorted slice `subset` is a sub-sequence of the sorted slice `superset`.
///
/// This is a high-performance, single-pass implementation that is the direct
/// equivalent of C++'s `std::includes`. It does not perform any allocations.
/// Time complexity is O(N+M), where N is the length of `superset` and M is the length of `subset`.
pub fn is_subset<T: Ord>(superset: &[T], subset: &[T]) -> bool {
	let mut sup_iter = superset.iter();
	let mut sub_iter = subset.iter();

	// Get the first item from the potential subset
	let mut current_sub = match sub_iter.next() {
		Some(item) => item,
		None => return true, // An empty set is a subset of any set
	};

	// Iterate through the superset, looking for each item from the subset in order.
	for current_sup in sup_iter {
		// If the superset item is less than the subset item we're looking for,
		// we haven't found it yet. Keep going.
		if current_sup < current_sub {
			continue;
		}

		// If the superset item is greater than the subset item, it means we've
		// "skipped over" the spot where it should have been. The subset item
		// cannot be in the superset, so we fail.
		if current_sup > current_sub {
			return false;
		}

		// If they are equal, we've found a match for `current_sub`.
		if current_sup == current_sub {
			// Now, we need to look for the *next* item in the subset.
			current_sub = match sub_iter.next() {
				Some(item) => item,
				// If there are no more items in the subset, we have successfully
				// found all of them. We're done.
				None => return true,
			};
		}
	}

	// If we reach the end of the superset but still have items left to find
	// in the subset, then it's not included.
	false
}

#[cfg(test)]
mod tests {
	use glam::Vec3;

	use super::*;

	extern crate alloc;

	#[derive(Debug, Clone, PartialEq, Eq, Hash)]
	pub struct Name(pub alloc::string::String);
	impl Component for Name {}
	impl Name {
		pub fn new(name: &str) -> Self { Self(alloc::string::String::from(name)) }
	}

	#[derive(Debug, Clone, PartialEq)]
	pub struct Transform {
		pub position: Vec3,
		pub rotation: glam::Quat,
		pub scale: Vec3,
	}

	impl Component for Transform {}

	impl Default for Transform {
		fn default() -> Self {
			Self {
				position: Vec3::ZERO,
				rotation: glam::Quat::IDENTITY,
				scale: Vec3::ONE,
			}
		}
	}

	#[test]
	fn test_world() {
		test_log::env_logger::Builder::default()
			.target(test_log::env_logger::fmt::Target::Stdout)
			.init();

		let mut world = World::new();

		let player1 = world.spawn().add(Name::new("Jane")).id();
		world.entity(player1).add(Name::new("Joey")).add(Transform {
			position: Vec3::new(1.0, 2.0, 3.0),
			..Default::default()
		});

		let player2 = world.spawn().id();
		world
			.entity(player2)
			.add(Transform {
				rotation: glam::Quat::from_rotation_x(90.0f32.to_radians()),
				..Default::default()
			})
			.add(Transform {
				rotation: glam::Quat::from_rotation_x(91.0f32.to_radians()),
				..Default::default()
			});

		world.entity(player1).remove::<Name>().remove::<Transform>();

		let query = world.query::<(&Transform, &Name)>();

		for (transform, name) in query.iter(&mut world) {
			println!("Entity with Name {:?} has Transform {:?}", name, transform);
		}

		world.despawn(player2);
	}
}
