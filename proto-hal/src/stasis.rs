//! This module contains the infrastructure proto-hal employs to coerce the Rust compiler into
//! enforcing *stasis*.
//!
//! Stasis is the foundational principle upon which proto-hal operates. The idea that
//! types can portray hardware state, and transitioning *state* is represented as transmuting
//! *type*.
//!
//! # Generated traits
//!
//! The types of resources and states are specific to a device, so the traits concerning them are defined by the
//! interface of the device, within the module of each field. The traits have the same names and meanings in the modules
//! of all fields:
//! - `State` is implemented for the states of the field.
//! - `Affordance` is implemented for resources that satisfy the affordance entitlements of the field, meaning software
//!   may write to the field.
//! - `Statewise` is implemented for resources that satisfy the statewise entitlements of the state the field inhabits,
//!   or of all states of the field if the field is dynamic.
//! - `HardwareAffordance` is implemented for resources where the field is dynamic, or hardware cannot write to the
//!   field.
//!
//! The module of a field contains only the traits that apply to the field. For example, the module of a field without
//! affordance entitlements does not define trait `Affordance`.
//!
//! Fields that assume the same schema share the types of their states, and trait `State`, so a function can be generic
//! over the states of any of them.
//!
//! The entitlement traits are implemented for the resource of the implicated field, or for a tuple of resources if
//! several fields are implicated. `Statewise` and `HardwareAffordance` also concern the state of the field itself, so
//! its resource is included. The docs of each trait state the type of the resources, and the entitlements.
//!
//! Gates require these traits, so a function that is generic over the state of a field in a gate has them as bounds.
//! For example, when writing to field `foo` requires `bar.{A, B}`, the following function accepts `bar` in either of
//! those states:
//!
//! ```ignore
//! fn enter_a<S>(foo: Foo<foo::B>, bar: &Bar<S>) -> Foo<foo::A>
//! where
//!     S: bar::State,
//!     Bar<S>: foo::Affordance,
//! {
//!     write! {
//!         baz::bang {
//!             foo(foo) => A,
//!             bar(&bar),
//!         }
//!     }
//! }
//! ```

use core::marker::PhantomData;

/// Implementors of this trait are type-stated resources. Since device resources have no size,
/// they must be "conjured" when the type context requires them to be.
pub trait Conjure {
    /// Produce the resource out of thin air.
    ///
    /// # Safety
    ///
    /// If the production of the resource is contextually unsound (meaning it violates or is
    /// performed external to the device model) this action renders hardware invariance claims
    /// to be moot.
    unsafe fn conjure() -> Self;
}

/// A container for a resource that is forbidden from being *changed*.
pub struct Frozen<Resource, Key> {
    /// The resource which is frozen.
    resource: Resource,
    /// The resource consumed to unfreeze the frozen resource.
    _key: PhantomData<Key>,
}

impl<Resource, Key> Frozen<Resource, Key>
where
    Resource: Conjure,
{
    /// Freeze a resource, ensuring the resource is not destructively
    /// mutated or moved.
    ///
    /// # Safety
    ///
    /// If the specified key [`K`] is invalid given the entanglements of the resource,
    /// the invariances assumed by the freezing of the resource are rendered moot.
    pub unsafe fn freeze<K>(resource: Resource) -> Frozen<Resource, K> {
        Frozen {
            resource,
            _key: PhantomData,
        }
    }

    /// Provide the required key to retrieve the resource.
    pub fn unfreeze(self, #[expect(unused)] key: Key) -> Resource {
        self.resource
    }
}

impl<Resource, Key> Conjure for Frozen<Resource, Key>
where
    Resource: Conjure,
{
    #[inline]
    unsafe fn conjure() -> Self {
        Self {
            resource: unsafe { Conjure::conjure() },
            _key: PhantomData,
        }
    }
}

/// A marker type for a dynamic state.
pub struct Dynamic;

impl Conjure for Dynamic {
    #[inline]
    unsafe fn conjure() -> Self {
        Dynamic
    }
}

macro_rules! numerics {
    {
        $($name:ident ($ty:ty) $(,)?)*
    } => {
        $(
            pub struct $name<const V: $ty>;

            impl<const V: $ty> Conjure for $name<V> {
                #[inline]
                unsafe fn conjure() -> Self {
                    $name
                }
            }

            impl<const V: $ty> $name<V> {
                pub fn value(&self) -> $ty {
                    V
                }
            }
        )*
    };
}

numerics! {
    Bool(bool),
    UInt8(u8),
    Int8(i8),
    UInt16(u16),
    Int16(i16),
    UInt32(u32),
    Int32(i32),
    UInt64(u64),
    Int64(i64),
}
