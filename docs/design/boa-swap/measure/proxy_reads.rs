// Copyright (c) Preck.Dev
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The cost of reading through a DOM proxy (issue 20 of `docs/design/boa-swap/milestone-3.md`, decision D6, and
//! `docs/design/boa-swap/proxies.md`): a million `list[i]` reads of an object that has an indexed getter, against a
//! million reads of a property of a plain object, from the same script loop.
//!
//! "The proxy" is the object that `js::dom::proxy` makes for a generated interface, whose internal methods call the
//! interface's indexed getter through `unwrap_dom` (until issue #1998 it was a `Proxy` with eight traps). The
//! interface here is the smallest that has one (a list of strings and `size`): what the program measures is the cost
//! that is the same for all 36 interfaces, and not the body of any one interface's getter.
//!
//! Each loop is `for (let i = 0; i < N; i++) { sink = o[i & 7]; }` and the program runs it five times for each of
//! six subjects, and prints the median of the five, the time per iteration, and that time less the time of the
//! empty loop (`sink = i & 7`), which is the **net cost of a read**:
//!
//! | subject | what it is |
//! | --- | --- |
//! | `plain` | an array of eight strings: `plain[i & 7]` |
//! | `object` | an ordinary object with eight properties named by digits: `object[i & 7]` |
//! | `proxy` | the DOM proxy: `list[i & 7]`, eight items, the indexed getter finds each |
//! | `proxy miss` | the same proxy, an index that the getter does not support: `list[8 + (i & 7)]`, which goes on to the prototype chain |
//! | `proxy expando` | the same proxy, a property that script put on it: `list.mark` |
//! | `proxy attribute` | the same proxy, an attribute of its prototype object, as `length` is: `list.size` |
//!
//! The threshold that issue 20 proposes for moving `host-objects` up the list is a proxy read of more than **50
//! times** a plain one; the program prints the two ratios (`proxy` over `plain`, and over `object`) and says whether
//! the threshold is passed.
//!
//! Run it in a release build:
//!
//! ```sh
//! cargo run --release -p preck-js --no-default-features --features boa --example proxy_reads
//! ```
//!
//! Options: `--reads 1000000` and `--runs 5`.

fn main() {
    #[cfg(all(
        feature = "boa",
        not(feature = "spidermonkey"),
        target_pointer_width = "64"
    ))]
    measure::main();

    #[cfg(not(all(
        feature = "boa",
        not(feature = "spidermonkey"),
        target_pointer_width = "64"
    )))]
    eprintln!(
        "proxy_reads measures js::dom, which is there on Boa and on 64-bit targets only: \
         build with --no-default-features --features boa"
    );
}

#[cfg(all(
    feature = "boa",
    not(feature = "spidermonkey"),
    target_pointer_width = "64"
))]
mod measure {
    use std::cell::RefCell;
    use std::ptr::{self, NonNull};
    use std::time::Instant;

    use boa_engine::object::{FunctionObjectBuilder, ObjectInitializer};
    use boa_engine::prelude::{Finalize, Trace};
    use boa_engine::property::Attribute;
    use boa_engine::{
        Context, JsError, JsNativeError, JsObject, JsResult, JsString, JsValue, NativeFunction,
        Source, js_string,
    };
    use js::context::JSContext;
    use js::dom::proxy::{self, ProxyOperations};
    use js::dom::{
        Dom, DomObject, DomRoot, DomStruct, PrototypeInitializer, Reflector, install_world,
        set_world_prototype, unwrap_dom, wrap_object,
    };
    use js::jsapi::{Heap, OnNewGlobalHookOption};
    use js::realm::AutoRealm;
    use js::rust::wrappers2::JS_NewGlobalObject;
    use js::rust::{JSEngine, RealmOptions, Runtime, SIMPLE_GLOBAL_CLASS};

    const LIST_ID: u16 = 1;
    const ITEMS: usize = 8;

    #[repr(C)]
    #[derive(Trace, Finalize)]
    struct Collection {
        reflector: Reflector,
        #[unsafe_ignore_trace]
        items: RefCell<Vec<String>>,
    }

    // SAFETY: `#[repr(C)]`, starts with a `Reflector`, and is only made by `new_collection`, which puts it in
    // the collector at once.
    unsafe impl DomStruct for Collection {}

    // SAFETY: as above.
    unsafe impl DomObject for Collection {
        type ReflectorType = ();

        fn reflector(&self) -> &Reflector {
            &self.reflector
        }

        fn derives(proto_id: u16) -> bool {
            proto_id == LIST_ID
        }
    }

    impl PrototypeInitializer for Collection {
        fn set_proto_id(&mut self, id: u16) {
            PrototypeInitializer::set_proto_id(&mut self.reflector, id);
        }
    }

    fn collection(target: &JsObject) -> JsResult<DomRoot<Collection>> {
        unwrap_dom::<Collection>(target)
            .ok_or_else(|| JsNativeError::typ().with_message("not a collection").into())
    }

    fn indexed_getter(_: &mut Context, target: &JsObject, index: u32) -> JsResult<Option<JsValue>> {
        Ok(collection(target)?
            .items
            .borrow()
            .get(index as usize)
            .map(|item| JsString::from(item.as_str()).into()))
    }

    fn length(_: &mut Context, target: &JsObject) -> JsResult<u32> {
        Ok(collection(target)?.items.borrow().len() as u32)
    }

    const OPS: ProxyOperations = ProxyOperations {
        indexed_getter: Some(indexed_getter),
        indexed_setter: None,
        named_getter: None,
        named_setter: None,
        named_deleter: None,
        length: Some(length),
        supported_names: None,
        unenumerable_named_properties: false,
        override_builtins: false,
    };

    fn size_getter(this: &JsValue, _: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
        let Some(object) = this.as_object() else {
            return Err(JsNativeError::typ().with_message("not a collection").into());
        };
        Ok((collection(&object)?.items.borrow().len() as u32).into())
    }

    fn make_list(_: &JsValue, _: &[JsValue], context: &mut Context) -> JsResult<JsValue> {
        let mut value = Collection {
            reflector: Reflector::new(),
            items: RefCell::new((0..ITEMS).map(|i| format!("item {i}")).collect()),
        };
        value.set_proto_id(LIST_ID);
        let object: DomRoot<Collection> = Dom::new(value).into();
        Ok(wrap_object(&*object, context).into())
    }

    fn set_up_world(context: &mut Context) -> JsResult<()> {
        install_world(context, 0);
        let getter =
            FunctionObjectBuilder::new(context.realm(), NativeFunction::from_fn_ptr(size_getter))
                .build();
        let prototype = ObjectInitializer::new(context)
            .accessor(
                js_string!("size"),
                Some(getter),
                None,
                Attribute::CONFIGURABLE,
            )
            .build();
        set_world_prototype(context, LIST_ID, &prototype);
        proxy::create_proxy_handler(context, LIST_ID, &OPS);
        context.register_global_builtin_callable(
            js_string!("makeList"),
            0,
            NativeFunction::from_fn_ptr(make_list),
        )?;
        Ok(())
    }

    /// The loop for `read`, a JavaScript expression of `o` and `i`, run `reads` times.
    fn script(read: &str, reads: u64) -> String {
        format!(
            "(() => {{ let sink; for (let i = 0; i < {reads}; i++) {{ sink = {read}; }} return sink; }})()"
        )
    }

    fn time(context: &mut Context, code: &str) -> Result<f64, JsError> {
        let start = Instant::now();
        context.eval(Source::from_bytes(code))?;
        Ok(start.elapsed().as_secs_f64())
    }

    fn median(mut values: Vec<f64>) -> f64 {
        values.sort_by(|a, b| a.partial_cmp(b).expect("times are numbers"));
        values[values.len() / 2]
    }

    fn option(name: &str, default: u64) -> u64 {
        let arguments: Vec<String> = std::env::args().collect();
        arguments
            .windows(2)
            .find(|pair| pair[0] == name)
            .and_then(|pair| pair[1].parse().ok())
            .unwrap_or(default)
    }

    pub fn main() {
        let reads = option("--reads", 1_000_000);
        let runs = option("--runs", 5) as usize;
        let engine = JSEngine::init().expect("the engine starts once in a process");
        let mut runtime = Runtime::new(engine.handle());
        let cx: &mut JSContext = runtime.cx();
        let options = RealmOptions::default();
        // SAFETY: the global is held by a `Heap` before anything else can allocate.
        let global = unsafe {
            JS_NewGlobalObject(
                cx,
                &SIMPLE_GLOBAL_CLASS,
                ptr::null_mut(),
                OnNewGlobalHookOption::FireOnNewGlobalHook,
                &*options,
            )
        };
        assert!(!global.is_null());
        let global = Heap::boxed(global);
        let mut realm = AutoRealm::new(cx, NonNull::new(global.get()).expect("a global"));
        let context = js::interop::context(&mut realm);
        set_up_world(context).expect("the world is set up");
        context
            .eval(Source::from_bytes(
                "globalThis.plain = ['item 0','item 1','item 2','item 3','item 4','item 5','item 6','item 7'];\
                 globalThis.object = {0:'item 0',1:'item 1',2:'item 2',3:'item 3',4:'item 4',5:'item 5',6:'item 6',7:'item 7'};\
                 globalThis.list = makeList(); list.mark = 'm';",
            ))
            .expect("the subjects are made");
        // The proxy reads what the plain array reads, or the measurement is of something else.
        let same = context
            .eval(Source::from_bytes(
                "list[3] === plain[3] && list.size === 8 && list.mark === 'm' && list[9] === undefined",
            ))
            .expect("the check runs");
        assert_eq!(same.as_boolean(), Some(true), "the subjects read the same");

        let subjects: [(&str, String); 5] = [
            ("loop only", script("i & 7", reads)),
            ("plain (array)", script("plain[i & 7]", reads)),
            ("object", script("object[i & 7]", reads)),
            ("proxy", script("list[i & 7]", reads)),
            ("proxy miss", script("list[8 + (i & 7)]", reads)),
        ];
        let expando = ("proxy expando", script("list.mark", reads));
        let attribute = ("proxy attribute", script("list.size", reads));
        let all: Vec<&(&str, String)> = subjects.iter().chain([&expando, &attribute]).collect();
        // A warm-up so that the first subject does not pay for the first collection.
        for (_, code) in &all {
            time(context, code).expect("the loop runs");
        }
        let mut medians = Vec::new();
        for (name, code) in &all {
            let times: Vec<f64> = (0..runs)
                .map(|_| time(context, code).expect("the loop runs"))
                .collect();
            medians.push((*name, median(times)));
        }
        let empty = medians[0].1;
        println!("{reads} reads, median of {runs} runs, release build");
        println!(
            "{:<16} {:>10} {:>12} {:>14}",
            "subject", "total ms", "ns / read", "net ns / read"
        );
        let mut net = Vec::new();
        for (name, seconds) in &medians {
            let per = seconds * 1e9 / reads as f64;
            let net_per = ((seconds - empty) * 1e9 / reads as f64).max(0.0);
            println!(
                "{name:<16} {:>10.1} {:>12.1} {:>14.1}",
                seconds * 1e3,
                per,
                net_per
            );
            net.push((*name, net_per));
        }
        let find = |name: &str| net.iter().find(|(n, _)| *n == name).expect("measured").1;
        let (plain, object, proxy_read) = (find("plain (array)"), find("object"), find("proxy"));
        let over_plain = proxy_read / plain.max(0.01);
        let over_object = proxy_read / object.max(0.01);
        println!("proxy read over plain array read: {over_plain:.1}x");
        println!("proxy read over ordinary object read: {over_object:.1}x");
        println!(
            "threshold (a proxy read of more than 50 times a plain read): {}",
            if over_plain.min(over_object) > 50.0 {
                "PASSED: host-objects moves up"
            } else {
                "not passed"
            }
        );
    }
}
