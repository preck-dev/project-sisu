/* Copyright (c) Preck.Dev
 *
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use dom_struct::dom_struct;
use js::context::JSContext;
use script_bindings::reflector::reflect_dom_object;
use servo_arc::Arc;
use style::shared_lock::{Locked, ToCssWithGuard};
use style::stylesheets::{CounterStyleRule, CssRuleType};

use super::cssrule::{CSSRule, SpecificCSSRule};
use super::cssstylesheet::CSSStyleSheet;
use crate::dom::bindings::codegen::Bindings::CSSCounterStyleRuleBinding::CSSCounterStyleRuleMethods;
use crate::dom::bindings::root::DomRoot;
use crate::dom::bindings::str::DOMString;
use crate::dom::cssgroupingrule::CSSGroupingRule;
use crate::dom::window::Window;

#[dom_struct]
pub(crate) struct CSSCounterStyleRule {
    css_rule: CSSRule,
    #[ignore_malloc_size_of = "Stylo"]
    #[no_trace]
    counter_style_rule: Arc<Locked<CounterStyleRule>>,
}

impl CSSCounterStyleRule {
    fn new_inherited(
        parent_rule: Option<&CSSGroupingRule>,
        parent_stylesheet: &CSSStyleSheet,
        counter_style_rule: Arc<Locked<CounterStyleRule>>,
    ) -> CSSCounterStyleRule {
        CSSCounterStyleRule {
            css_rule: CSSRule::new_inherited(parent_rule, parent_stylesheet),
            counter_style_rule,
        }
    }

    pub(crate) fn new(
        cx: &mut JSContext,
        window: &Window,
        parent_rule: Option<&CSSGroupingRule>,
        parent_stylesheet: &CSSStyleSheet,
        counter_style_rule: Arc<Locked<CounterStyleRule>>,
    ) -> DomRoot<CSSCounterStyleRule> {
        reflect_dom_object(
            cx,
            Box::new(CSSCounterStyleRule::new_inherited(
                parent_rule,
                parent_stylesheet,
                counter_style_rule,
            )),
            window,
        )
    }
}

impl CSSCounterStyleRuleMethods<crate::DomTypeHolder> for CSSCounterStyleRule {
    /// <https://drafts.csswg.org/css-counter-styles-3/#dom-csscounterstylerule-name>
    fn Name(&self) -> DOMString {
        let guard = self.css_rule.shared_lock().read();
        self.counter_style_rule
            .read_with(&guard)
            .name()
            .0
            .to_string()
            .into()
    }
}

impl SpecificCSSRule for CSSCounterStyleRule {
    fn ty(&self) -> CssRuleType {
        CssRuleType::CounterStyle
    }

    fn get_css(&self) -> DOMString {
        let guard = self.css_rule.shared_lock().read();
        self.counter_style_rule
            .read_with(&guard)
            .to_css_string(&guard)
            .into()
    }
}
