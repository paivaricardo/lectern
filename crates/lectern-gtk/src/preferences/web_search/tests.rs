// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

//! The Web Search group, alone in a window: the default, each engine, the
//! address that is not valid and the one that is, and what it says to be
//! stored. The group has no core: it takes the engine and says the engine, so
//! these tests need none.

use super::*;
use crate::testing::display::{settle, start_application, wait_for_frames, wait_until};
use crate::testing::widget_inspection::find_all_descendants_by_type;
use crate::testing::ComponentTester;

/// The address of a search engine at home.
const HOME: &str = "http://search.home/?q=%s";
/// One on the web.
const WEB: &str = "https://search.example.org/?q=%s";

/// The group in a window.
struct Rig {
    group: ComponentTester<WebSearch>,
    window: adw::ApplicationWindow,
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.window.destroy();
    }
}

fn rig(engine: SearchEngine) -> Rig {
    let app = start_application();
    let group = ComponentTester::<WebSearch>::launch(Init { engine });
    let page = adw::PreferencesPage::new();
    page.add(group.widget());
    let window = adw::ApplicationWindow::new(&app);
    window.set_default_size(640, 700);
    window.set_content(Some(&page));
    window.present();
    wait_until("the window", || window.is_mapped());
    wait_for_frames(&window, 2);
    let rig = Rig { group, window };
    rig.settle();
    rig
}

fn address_of(text: &str) -> SearchAddress {
    SearchAddress::new(text).expect("an address")
}

fn custom(text: &str) -> SearchEngine {
    SearchEngine::Custom(address_of(text))
}

impl Rig {
    fn settle(&self) {
        self.group.process_events();
        settle();
    }

    fn engine_row(&self) -> adw::ComboRow {
        self.group.model().engine.clone()
    }

    fn address_row(&self) -> adw::EntryRow {
        self.group.model().address.clone()
    }

    /// The name that the combo shows.
    fn shown(&self) -> String {
        let row = self.engine_row();
        row.selected_item()
            .and_downcast::<gtk::StringObject>()
            .map(|name| name.string().to_string())
            .expect("a row is selected")
    }

    /// The person moves the combo to `engine`'s name.
    fn pick(&self, name: &str) {
        let at = names()
            .iter()
            .position(|each| each == name)
            .expect("a name of the combo");
        self.engine_row()
            .set_selected(u32::try_from(at).expect("a row"));
        self.settle();
    }

    /// The person types: the row's text becomes `text`.
    fn type_in(&self, text: &str) {
        self.address_row().set_text(text);
        self.settle();
    }

    fn show(&self, engine: SearchEngine) {
        self.group.send_input(Input::Show(engine));
        self.settle();
    }

    fn said(&self) -> Vec<Output> {
        let mut all = Vec::new();
        while let Some(output) = self.group.try_recv_output() {
            all.push(output);
        }
        all
    }

    fn description(&self) -> String {
        self.group.model().shape.description.clone()
    }

    /// The button of Apply, if the row has it on screen.
    fn apply_on_screen(&self) -> bool {
        find_all_descendants_by_type::<gtk::Button>(&self.address_row())
            .iter()
            .any(|button| button.has_css_class("suggested-action") && button.is_mapped())
    }

    /// The group has not hidden the button of Apply.
    fn apply_button_there(&self) -> bool {
        apply_button(&self.address_row()).is_some_and(|button| button.is_visible())
    }

    fn red(&self) -> bool {
        self.address_row().has_css_class("error")
    }
}

#[gtk::test]
fn the_default_is_duckduckgo_and_the_address_row_is_not_there() {
    let rig = rig(SearchEngine::default());

    assert_eq!(rig.shown(), "DuckDuckGo");
    assert!(!rig.address_row().is_visible());
    assert!(
        !rig.description().contains("stands for"),
        "{}",
        rig.description()
    );
    assert!(rig.said().is_empty(), "showing is not choosing");
}

#[gtk::test]
fn the_combo_has_the_six_engines_in_the_order_of_the_design() {
    let rig = rig(SearchEngine::default());

    let row = rig.engine_row();
    let model = row.model().expect("a model");
    let names: Vec<String> = (0..model.n_items())
        .filter_map(|at| model.item(at).and_downcast::<gtk::StringObject>())
        .map(|name| name.string().to_string())
        .collect();
    assert_eq!(
        names,
        [
            "DuckDuckGo",
            "Startpage",
            "Ecosia",
            "Google",
            "Bing",
            "Custom"
        ]
    );
    assert_eq!(row.title(), "Search Engine");
}

#[gtk::test]
fn each_engine_that_is_stored_is_shown() {
    let rig = rig(SearchEngine::default());
    for (name, engine) in ["DuckDuckGo", "Startpage", "Ecosia", "Google", "Bing"]
        .into_iter()
        .zip(SearchEngine::PRESETS)
    {
        rig.show(engine);

        assert_eq!(rig.shown(), name);
        assert!(!rig.address_row().is_visible(), "{name}");
    }
    rig.show(custom(WEB));
    assert_eq!(rig.shown(), "Custom");
    assert!(rig.address_row().is_visible());
    assert_eq!(rig.said(), [], "none of it is a choice");
}

#[gtk::test]
fn each_engine_that_is_chosen_is_said_and_stored_as_it_is() {
    let rig = rig(custom(WEB));
    for (name, engine) in ["DuckDuckGo", "Startpage", "Ecosia", "Google", "Bing"]
        .into_iter()
        .zip(SearchEngine::PRESETS)
    {
        rig.pick(name);

        assert_eq!(rig.said(), [Output::Chosen(engine.clone())], "{name}");
        // The host stores it and shows it back.
        rig.show(engine);
        // The next one is not the engine that is stored.
        rig.show(custom(WEB));
    }
}

#[gtk::test]
fn the_engine_that_is_stored_already_is_not_chosen_again() {
    let rig = rig(SearchEngine::Google);

    rig.pick("Google");

    assert!(rig.said().is_empty());
}

#[gtk::test]
fn a_stored_custom_address_shows_in_the_row_and_is_valid() {
    let rig = rig(custom(HOME));

    assert_eq!(rig.shown(), "Custom");
    assert_eq!(rig.address_row().text(), HOME);
    assert!(!rig.red());
    assert!(
        rig.description().contains("stands for that text"),
        "{}",
        rig.description()
    );
}

#[gtk::test]
fn custom_without_an_address_shows_an_empty_row_and_stores_nothing() {
    let rig = rig(SearchEngine::Bing);

    rig.pick("Custom");

    assert_eq!(rig.shown(), "Custom");
    assert!(rig.address_row().is_visible());
    assert_eq!(rig.address_row().text(), "");
    assert!(!rig.apply_on_screen(), "nothing to apply");
    assert!(!rig.red(), "an empty row has nothing wrong yet");
    assert!(rig.said().is_empty(), "no address, no engine to store");
    // A change of another setting is told to the group: Custom stays chosen.
    rig.show(SearchEngine::Bing);
    assert_eq!(rig.shown(), "Custom");
    assert!(rig.address_row().is_visible());
}

#[gtk::test]
fn an_address_without_percent_s_turns_the_row_red_and_takes_apply_away() {
    let rig = rig(SearchEngine::default());
    rig.pick("Custom");

    rig.type_in("https://search.example.org/?q=");

    assert!(rig.red());
    assert!(!rig.apply_button_there());
    assert!(!rig.apply_on_screen());
    assert!(
        rig.description().contains("has <tt>%s</tt> in it"),
        "the group says why: {}",
        rig.description()
    );
    // Enter does nothing.
    rig.group.send_input(Input::Apply);
    rig.settle();
    assert!(rig.said().is_empty());
}

#[gtk::test]
fn addresses_that_are_not_web_addresses_with_percent_s_are_refused() {
    let rig = rig(SearchEngine::default());
    rig.pick("Custom");

    for text in [
        "javascript:alert(1)//%s",
        "ftp://search.example.org/?q=%s",
        "file:///etc/hosts?%s",
        "search.example.org/?q=%s",
        "https:///?q=%s",
        "https://search.example.org/?q=%s and more",
        "just words %s",
    ] {
        rig.type_in(text);

        assert!(rig.red(), "{text}");
        assert!(!rig.apply_button_there(), "{text}");
        rig.group.send_input(Input::Apply);
        rig.settle();
        assert!(rig.said().is_empty(), "{text}");
    }
}

#[gtk::test]
fn a_valid_address_gets_apply_and_is_stored_as_a_custom_engine() {
    for text in [WEB, HOME] {
        let rig = rig(SearchEngine::default());
        rig.pick("Custom");

        rig.type_in(text);

        assert!(!rig.red(), "{text}");
        assert!(rig.apply_button_there(), "{text}");
        assert!(rig.said().is_empty(), "it waits for Apply");
        rig.group.send_input(Input::Apply);
        rig.settle();
        assert_eq!(rig.said(), [Output::Chosen(custom(text))], "{text}");
    }
}

#[gtk::test]
fn the_apply_button_is_on_screen_as_soon_as_the_address_is_valid() {
    let rig = rig(SearchEngine::default());
    rig.pick("Custom");

    // One character at a time, as typed: the last one makes it valid.
    let mut typed = String::new();
    for character in WEB.chars() {
        typed.push(character);
        rig.type_in(&typed);
    }
    wait_until("the button", || rig.apply_on_screen());

    rig.type_in("https://search.example.org/?q=");
    wait_until("the button gone", || !rig.apply_on_screen());
}

#[gtk::test]
fn the_address_is_stored_without_the_space_around_it() {
    let rig = rig(SearchEngine::default());
    rig.pick("Custom");

    rig.type_in(&format!("  {WEB}  "));
    rig.group.send_input(Input::Apply);
    rig.settle();

    assert_eq!(rig.said(), [Output::Chosen(custom(WEB))]);
}

#[gtk::test]
fn the_error_says_what_is_wrong_in_words_and_goes_when_the_address_is_right() {
    let rig = rig(SearchEngine::default());
    rig.pick("Custom");
    rig.type_in("nonsense");
    let wrong = rig.description();
    assert!(wrong.contains("starts with http:// or https://"), "{wrong}");

    rig.type_in(WEB);

    assert!(!rig.description().contains("starts with"));
    assert!(!rig.red());
}

#[gtk::test]
fn a_change_of_another_setting_does_not_take_the_text_from_under_the_cursor() {
    let rig = rig(custom(WEB));
    rig.type_in("https://other.example.org/?q=");

    // The popover changed the size: the group is shown the same engine again.
    rig.show(custom(WEB));

    assert_eq!(rig.address_row().text(), "https://other.example.org/?q=");
    assert!(rig.red());
}

#[gtk::test]
fn another_address_that_is_stored_replaces_the_text() {
    let rig = rig(custom(WEB));

    rig.show(custom(HOME));

    assert_eq!(rig.address_row().text(), HOME);
    assert!(rig.said().is_empty());
}

#[gtk::test]
fn choosing_custom_again_brings_the_address_back_and_stores_it() {
    let rig = rig(custom(HOME));
    rig.pick("Google");
    assert_eq!(rig.said(), [Output::Chosen(SearchEngine::Google)]);
    rig.show(SearchEngine::Google);

    rig.pick("Custom");

    assert_eq!(rig.address_row().text(), HOME);
    assert_eq!(rig.said(), [Output::Chosen(custom(HOME))]);
}

#[gtk::test]
fn the_row_of_the_address_has_a_name_and_says_when_it_is_not_valid() {
    let rig = rig(custom(WEB));
    let row = rig.address_row();
    assert_eq!(row.title(), "Search Address");

    rig.type_in("nonsense");

    let widget = row.upcast_ref::<gtk::Widget>();
    assert!(gtk::test_accessible_has_state(
        widget,
        gtk::AccessibleState::Invalid
    ));
    assert!(gtk::test_accessible_has_property(
        widget,
        gtk::AccessibleProperty::Description
    ));
    rig.type_in(WEB);
    assert!(!gtk::test_accessible_has_property(
        widget,
        gtk::AccessibleProperty::Description
    ));
}

#[gtk::test]
fn a_choice_that_goes_back_before_the_core_answers_is_said_too() {
    let rig = rig(SearchEngine::default());

    // The core has not answered the first one: the group is still shown the
    // engine that was stored.
    rig.pick("Bing");
    rig.pick("DuckDuckGo");

    assert_eq!(
        rig.said(),
        [
            Output::Chosen(SearchEngine::Bing),
            Output::Chosen(SearchEngine::DuckDuckGo)
        ],
        "the last word is the person's, and it is the stored engine again"
    );
}

#[gtk::test]
fn custom_chosen_again_before_the_core_answers_is_said_too() {
    let rig = rig(custom(WEB));

    rig.pick("Bing");
    rig.pick("Custom");

    assert_eq!(
        rig.said(),
        [
            Output::Chosen(SearchEngine::Bing),
            Output::Chosen(custom(WEB))
        ]
    );
}

#[gtk::test]
fn custom_at_the_end_of_a_long_page_brings_the_address_into_sight_with_the_focus() {
    let app = start_application();
    let group = ComponentTester::<WebSearch>::launch(Init {
        engine: SearchEngine::Bing,
    });
    let page = adw::PreferencesPage::new();
    let above = adw::PreferencesGroup::new();
    for at in 0..14 {
        above.add(&adw::ActionRow::builder().title(format!("Row {at}")).build());
    }
    page.add(&above);
    page.add(group.widget());
    let window = adw::ApplicationWindow::new(&app);
    window.set_default_size(640, 420);
    window.set_content(Some(&page));
    window.present();
    wait_until("the window", || window.is_mapped());
    wait_for_frames(&window, 2);
    let scrolled = find_all_descendants_by_type::<gtk::ScrolledWindow>(&page)
        .into_iter()
        .find(|scrolled| scrolled.vadjustment().upper() > scrolled.vadjustment().page_size())
        .expect("a page that scrolls");
    let adjustment = scrolled.vadjustment();
    adjustment.set_value(adjustment.upper() - adjustment.page_size());
    wait_for_frames(&window, 2);
    settle();

    group.widget().set_visible(true);
    let engine = group.model().engine.clone();
    engine.set_selected(CUSTOM);
    let address = group.model().address.clone();
    wait_until("the focus is in the address", || {
        group.process_events();
        address.focus_child().is_some() || address.has_focus()
    });
    wait_for_frames(&window, 3);
    settle();

    let bounds = address
        .compute_bounds(&scrolled)
        .expect("the address is in the page");
    assert!(
        bounds.y() >= 0.0
            && bounds.y() + bounds.height()
                <= f32::from(i16::try_from(scrolled.height()).expect("a height")) + 0.5,
        "the address is in sight: {bounds:?} in a page {} px high",
        scrolled.height()
    );
    window.destroy();
}
