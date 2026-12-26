// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The measurement behind the representation of `js::dom::Dom<T>` (issue 8 of
//! `docs/design/boa-swap/milestone-2.md`, and its section 3, last item).
//!
//! A handle to a DOM object on Boa can hold Boa's own handle, a `Gc<T>`, which points at the
//! allocation; or it can hold a pointer to the value, as `Dom<T>` does on SpiderMonkey, and make
//! Boa's handle again from that pointer (`Gc::from_ref`) whenever the count has to change or
//! the collector asks. `js::dom::Dom` is the first. The second is in this file, as `ValueDom`,
//! written as well as it can be with what Boa's collector offers, so that the two can be put
//! side by side. A bare `Gc<T>` is measured as well, to show what the wrapper costs, and so is a copy of
//! a pointer, which is all that a `Dom<T>` costs on SpiderMonkey.
//!
//! It prints:
//!
//! 1. the cost of 10 million clone-and-drop pairs;
//! 2. the cost of 10 million dereferences;
//! 3. the time of one collection that frees nothing, over a tree of 100,000 and of 1,000,000
//!    objects with three handles each, because the second representation also does its
//!    arithmetic whenever the collector traces a handle;
//! 4. the cost of `as_ref_slice`, which the second representation gets for nothing;
//! 5. the cost of allocating and freeing 1,000,000 objects, and whether this build counts live
//!    objects, so that two runs give the cost of the count.
//!
//! Run it in a release build, once without and once with the count:
//!
//! ```sh
//! cargo run --release -p preck-js --no-default-features --features boa --example dom_handles
//! cargo run --release -p preck-js --no-default-features --features boa,dom-live-count --example dom_handles
//! ```
//!
//! Each figure is the median of seven runs, with the least of them beside it.

fn main() {
    #[cfg(all(
        feature = "boa",
        not(feature = "spidermonkey"),
        target_pointer_width = "64"
    ))]
    measure::run();

    #[cfg(not(all(
        feature = "boa",
        not(feature = "spidermonkey"),
        target_pointer_width = "64"
    )))]
    eprintln!(
        "dom_handles measures js::dom, which is there on Boa and on 64-bit targets only: \
         build with --no-default-features --features boa"
    );
}

#[cfg(all(
    feature = "boa",
    not(feature = "spidermonkey"),
    target_pointer_width = "64"
))]
mod measure {
    use std::hint::black_box;
    use std::marker::PhantomData;
    use std::mem::{self, ManuallyDrop};
    use std::ops::Deref;
    use std::ptr::NonNull;
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    use boa_engine::gc::{
        Finalize, Gc, GcRefCell, Trace, Tracer, control, finalizer_safe, force_collect,
    };
    use js::dom::{Dom, DomSlice, DomStruct, live_objects};

    /// How many clone-and-drop pairs, and how many dereferences.
    const OPERATIONS: usize = 10_000_000;
    /// The operations go round this many objects, so that they are not all on one.
    const OBJECTS: usize = 1024;
    /// Every figure is taken this many times.
    const RUNS: usize = 7;
    /// The length of the row that `as_ref_slice` is measured on.
    const ROW: usize = 8;
    /// How many times `as_ref_slice` is called.
    const CALLS: usize = 1_000_000;
    /// How many objects are allocated and freed for the cost of the count.
    const ALLOCATIONS: usize = 1_000_000;

    // --- The other representation: a pointer to the value --------------------------------

    /// A handle that holds a pointer to the value, not to the allocation. It owns one count of
    /// the allocation, as a `Gc` does, and gets at the count through `Gc::from_ref`.
    ///
    /// `Gc::from_ref` is the only way from a value to its allocation that Boa's collector
    /// offers, and it always counts a new handle. So every operation here makes a counted handle first and
    /// then takes back what it did not want. The handle is made for the type `()`, so that
    /// nothing here needs to know that `T` can be traced: the allocation remembers its own
    /// type's functions.
    #[repr(transparent)]
    pub struct ValueDom<T> {
        value: NonNull<T>,
        marker: PhantomData<Rc<T>>,
    }

    impl<T: Trace + 'static> ValueDom<T> {
        pub fn new(value: T) -> ValueDom<T> {
            let handle = Gc::new(value);
            let value = NonNull::from(&*handle);
            // The count of the first handle becomes the count of this one.
            mem::forget(handle);
            ValueDom {
                value,
                marker: PhantomData,
            }
        }
    }

    impl<T> ValueDom<T> {
        /// Takes back the count that this handle owns.
        fn give_back(&self) {
            let mut counted = self.counted();
            // SAFETY: two handles are dropped here: a copy, for the count that `counted` added,
            // and the one in `counted`, for the count of `self`. The caller uses neither `self`
            // nor its count again.
            unsafe {
                drop(std::ptr::read(&*counted));
                ManuallyDrop::drop(&mut counted);
            }
        }

        /// One more counted handle to the allocation, which the caller has to account for.
        fn counted(&self) -> ManuallyDrop<Gc<()>> {
            // SAFETY: `value` is the value of a live allocation of the collector, whose
            // alignment is 16 at most, and a `()` at its start is at offset 0 of it.
            ManuallyDrop::new(unsafe { Gc::<()>::from_ref(self.value.cast::<()>().as_ref()) })
        }
    }

    impl<T> Clone for ValueDom<T> {
        fn clone(&self) -> ValueDom<T> {
            // The new count is the clone's.
            let _counted = self.counted();
            ValueDom {
                value: self.value,
                marker: PhantomData,
            }
        }
    }

    impl<T> Drop for ValueDom<T> {
        fn drop(&mut self) {
            // While the collector drops values no handle can be made (`Gc::from_ref` asserts
            // it), so `run_finalizer` gave this one back before.
            if finalizer_safe() {
                self.give_back();
            }
        }
    }

    impl<T> Deref for ValueDom<T> {
        type Target = T;

        fn deref(&self) -> &T {
            // SAFETY: this handle owns a count of the allocation, so the value is alive.
            unsafe { self.value.as_ref() }
        }
    }

    impl<T> Finalize for ValueDom<T> {}

    // SAFETY: each method does what the method of `Gc` does, on a handle that is made for the
    // call and whose count is taken back after it.
    unsafe impl<T> Trace for ValueDom<T> {
        unsafe fn trace(&self, tracer: &mut Tracer) {
            let mut counted = self.counted();
            // SAFETY: as for the caller, which is the collector. The handle was made above and
            // is dropped once.
            unsafe {
                Trace::trace(&*counted, tracer);
                ManuallyDrop::drop(&mut counted);
            }
        }

        unsafe fn trace_non_roots(&self) {
            let mut counted = self.counted();
            // SAFETY: as above.
            unsafe {
                Trace::trace_non_roots(&*counted);
                ManuallyDrop::drop(&mut counted);
            }
        }

        fn run_finalizer(&self) {
            // Called for a value that is about to be swept, before any value is dropped.
            self.give_back();
        }
    }

    /// What `as_ref_slice` is on SpiderMonkey, and can be with this representation: the same
    /// bytes, read as references.
    fn value_doms_as_ref_slice<T>(row: &[ValueDom<T>]) -> &[&T] {
        // SAFETY: a `ValueDom<T>` is `#[repr(transparent)]` over a pointer to a live `T`.
        unsafe { &*(std::ptr::from_ref(row) as *const [&T]) }
    }

    // --- The objects that are measured ----------------------------------------------------

    /// An object with a number to read and room for three handles to others of its kind, which
    /// is what the three ways of holding a handle are measured on.
    trait Item: Sized {
        /// The handle of this way.
        type Handle: Clone + Deref<Target = Self>;

        /// What the way is called in the table.
        const NAME: &'static str;

        fn allocate(number: usize) -> Self::Handle;
        fn number(&self) -> u64;
        fn link(&self, slot: usize, to: &Self::Handle);
    }

    macro_rules! item {
        ($(#[$doc:meta])* $item:ident, $handle:ident, $name:expr, $allocate:expr) => {
            $(#[$doc])*
            #[repr(C)]
            #[derive(Trace, Finalize)]
            struct $item {
                #[unsafe_ignore_trace]
                number: u64,
                links: GcRefCell<[Option<$handle<$item>>; 3]>,
            }

            impl Item for $item {
                type Handle = $handle<$item>;

                const NAME: &'static str = $name;

                fn allocate(number: usize) -> $handle<$item> {
                    $allocate($item {
                        number: number as u64,
                        links: GcRefCell::new([None, None, None]),
                    })
                }

                fn number(&self) -> u64 {
                    self.number
                }

                fn link(&self, slot: usize, to: &$handle<$item>) {
                    self.links.borrow_mut()[slot] = Some(to.clone());
                }
            }
        };
    }

    item!(
        /// Held by `js::dom::Dom`.
        DomItem,
        Dom,
        "js::dom::Dom<T>, which holds a Gc<T>",
        Dom::new
    );
    item!(
        /// Held by the other representation.
        ValueItem,
        ValueDom,
        "a pointer to the value, with Gc::from_ref",
        ValueDom::new
    );
    item!(
        /// Held by Boa's own handle, with nothing of ours round it.
        GcItem,
        Gc,
        "a bare Gc<T>",
        Gc::new
    );

    // SAFETY: `#[repr(C)]`, aligned to 8, and only made in the call that allocates it.
    unsafe impl DomStruct for DomItem {}

    // --- Taking the time -------------------------------------------------------------------

    struct Timing {
        median: Duration,
        least: Duration,
    }

    fn timing(mut run: impl FnMut()) -> Timing {
        let mut times: Vec<Duration> = (0..RUNS)
            .map(|_| {
                let start = Instant::now();
                run();
                start.elapsed()
            })
            .collect();
        times.sort();
        Timing {
            median: times[RUNS / 2],
            least: times[0],
        }
    }

    /// Nanoseconds for each of `count` things.
    fn each(time: Duration, count: usize) -> f64 {
        time.as_secs_f64() * 1e9 / count as f64
    }

    fn milliseconds(time: Duration) -> f64 {
        time.as_secs_f64() * 1e3
    }

    /// Runs a part of the measurement on a thread of its own, so that it starts with an empty
    /// heap and leaves nothing for the next part.
    fn on_a_thread_of_its_own(part: impl FnOnce() + Send + 'static) {
        std::thread::spawn(part)
            .join()
            .expect("a part of the measurement panicked");
    }

    // --- 1 and 2: clone and drop, and dereference -------------------------------------------

    fn clone_and_drop<I: Item>() {
        let objects: Vec<I::Handle> = (0..OBJECTS).map(I::allocate).collect();
        let pairs = timing(|| {
            for index in 0..OPERATIONS {
                let handle = black_box(&objects[index % OBJECTS]);
                let clone = handle.clone();
                black_box(&clone);
                drop(clone);
            }
        });
        let reads = timing(|| {
            let mut sum = 0u64;
            for index in 0..OPERATIONS {
                let handle = black_box(&objects[index % OBJECTS]);
                sum = sum.wrapping_add(handle.number());
            }
            black_box(sum);
        });
        println!(
            "| {} | {:.1} ms ({:.2} ns each; least {:.1} ms) | {:.1} ms ({:.2} ns each; least {:.1} ms) |",
            I::NAME,
            milliseconds(pairs.median),
            each(pairs.median, OPERATIONS),
            milliseconds(pairs.least),
            milliseconds(reads.median),
            each(reads.median, OPERATIONS),
            milliseconds(reads.least),
        );
    }

    /// What a `Dom<T>` costs on SpiderMonkey: it is a pointer, a clone copies it, and dropping
    /// it does nothing.
    fn copy_of_a_pointer() {
        let objects: Vec<Box<u64>> = (0..OBJECTS).map(|number| Box::new(number as u64)).collect();
        let pointers: Vec<NonNull<u64>> = objects
            .iter()
            .map(|object| NonNull::from(&**object))
            .collect();
        let pairs = timing(|| {
            for index in 0..OPERATIONS {
                let pointer = black_box(&pointers[index % OBJECTS]);
                let copy = *pointer;
                black_box(&copy);
            }
        });
        let reads = timing(|| {
            let mut sum = 0u64;
            for index in 0..OPERATIONS {
                let pointer = black_box(&pointers[index % OBJECTS]);
                // SAFETY: the boxes are alive until the end of the function.
                sum = sum.wrapping_add(unsafe { *pointer.as_ref() });
            }
            black_box(sum);
        });
        println!(
            "| a copy of a pointer, as Dom<T> on SpiderMonkey | {:.1} ms ({:.2} ns each; least {:.1} ms) | {:.1} ms ({:.2} ns each; least {:.1} ms) |",
            milliseconds(pairs.median),
            each(pairs.median, OPERATIONS),
            milliseconds(pairs.least),
            milliseconds(reads.median),
            each(reads.median, OPERATIONS),
            milliseconds(reads.least),
        );
    }

    // --- 3: a collection that frees nothing --------------------------------------------------

    /// Builds a tree of `count` objects, each with a handle to its parent and to its two
    /// children, held from outside by the handle to the first; and times a collection of it.
    fn collection<I: Item>(count: usize) -> Timing {
        let objects: Vec<I::Handle> = (0..count).map(I::allocate).collect();
        for (index, object) in objects.iter().enumerate() {
            if index > 0 {
                object.link(0, &objects[(index - 1) / 2]);
            }
            for (slot, child) in [(1, 2 * index + 1), (2, 2 * index + 2)] {
                if child < count {
                    object.link(slot, &objects[child]);
                }
            }
        }
        let root = objects[0].clone();
        drop(objects);

        let live_before = control::live_allocations();
        let time = timing(force_collect);
        assert_eq!(
            control::live_allocations(),
            live_before,
            "the collections were to free nothing"
        );
        assert_eq!(live_before, count);

        drop(root);
        force_collect();
        assert_eq!(control::live_allocations(), 0, "the tree is freed");
        time
    }

    fn collections<I: Item>() {
        let small = collection::<I>(100_000);
        let large = collection::<I>(1_000_000);
        println!(
            "| {} | {:.2} ms (least {:.2}) | {:.1} ms (least {:.1}) |",
            I::NAME,
            milliseconds(small.median),
            milliseconds(small.least),
            milliseconds(large.median),
            milliseconds(large.least),
        );
    }

    // --- 4: as_ref_slice ---------------------------------------------------------------------

    fn sum_of<I: Item>(row: &[&I]) -> u64 {
        row.iter()
            .fold(0u64, |sum, item| sum.wrapping_add(item.number()))
    }

    fn rows_as_references() {
        let handles: Vec<Dom<DomItem>> = (0..ROW).map(DomItem::allocate).collect();
        let ours = timing(|| {
            let mut sum = 0u64;
            for _ in 0..CALLS {
                let row = black_box(&handles);
                sum = sum.wrapping_add(sum_of::<DomItem>(&row.as_ref_slice()));
            }
            black_box(sum);
        });

        let pointers: Vec<ValueDom<ValueItem>> = (0..ROW).map(ValueItem::allocate).collect();
        let theirs = timing(|| {
            let mut sum = 0u64;
            for _ in 0..CALLS {
                let row = black_box(&pointers);
                sum = sum.wrapping_add(sum_of::<ValueItem>(value_doms_as_ref_slice(row)));
            }
            black_box(sum);
        });

        println!(
            "| {} | {:.1} ns for each call (least {:.1}) |",
            DomItem::NAME,
            each(ours.median, CALLS),
            each(ours.least, CALLS),
        );
        println!(
            "| {} | {:.1} ns for each call (least {:.1}) |",
            ValueItem::NAME,
            each(theirs.median, CALLS),
            each(theirs.least, CALLS),
        );
    }

    // --- 5: allocating and freeing, with or without the count ---------------------------------

    fn allocate_and_free() {
        // No collection while the objects are allocated: the one that frees them is timed.
        control::set_threshold(usize::MAX);
        let mut allocate = Vec::with_capacity(RUNS);
        let mut free = Vec::with_capacity(RUNS);
        for _ in 0..RUNS {
            let start = Instant::now();
            let objects: Vec<Dom<DomItem>> = (0..ALLOCATIONS).map(DomItem::allocate).collect();
            allocate.push(start.elapsed());
            black_box(&objects);

            let start = Instant::now();
            drop(objects);
            force_collect();
            free.push(start.elapsed());
            assert_eq!(control::live_allocations(), 0);
        }
        allocate.sort();
        free.sort();
        println!(
            "| {} | {:.1} ns for each object (least {:.1}) | {:.1} ns for each object (least {:.1}) |",
            match live_objects() {
                Some(_) => "counted (debug build, or the feature dom-live-count)",
                None => "not counted (release build without the feature)",
            },
            each(allocate[RUNS / 2], ALLOCATIONS),
            each(allocate[0], ALLOCATIONS),
            each(free[RUNS / 2], ALLOCATIONS),
            each(free[0], ALLOCATIONS),
        );
    }

    pub fn run() {
        if cfg!(debug_assertions) {
            println!("This is a debug build. The figures mean nothing: run with --release.\n");
        }

        println!("1 and 2. {OPERATIONS} clone-and-drop pairs, and {OPERATIONS} dereferences");
        println!();
        println!("| The handle | Clone and drop | Dereference |");
        println!("| --- | --- | --- |");
        on_a_thread_of_its_own(clone_and_drop::<DomItem>);
        on_a_thread_of_its_own(clone_and_drop::<ValueItem>);
        on_a_thread_of_its_own(clone_and_drop::<GcItem>);
        on_a_thread_of_its_own(copy_of_a_pointer);
        println!();

        println!("3. One collection that frees nothing, of a tree with three handles to an object");
        println!();
        println!("| The handle | 100,000 objects | 1,000,000 objects |");
        println!("| --- | --- | --- |");
        on_a_thread_of_its_own(collections::<DomItem>);
        on_a_thread_of_its_own(collections::<ValueItem>);
        on_a_thread_of_its_own(collections::<GcItem>);
        println!();

        println!("4. as_ref_slice on a row of {ROW} handles, and reading a number through each");
        println!();
        println!("| The handle | as_ref_slice |");
        println!("| --- | --- |");
        on_a_thread_of_its_own(rows_as_references);
        println!();

        println!("5. Dom::new for {ALLOCATIONS} objects, and dropping and collecting them");
        println!();
        println!("| This build | Allocate | Free |");
        println!("| --- | --- | --- |");
        on_a_thread_of_its_own(allocate_and_free);
    }
}
