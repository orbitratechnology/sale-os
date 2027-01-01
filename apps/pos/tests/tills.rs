//! Several tills in one shop, as their owner does it: one becomes the main till and shows a code, a
//! new one joins with it from its first page, and both say how they stand.

mod support;

use pos_runtime::api;
use support::{At, Keychain, TestTill};

fn page(till: &mut TestTill, name: &str) {
    till.keys(&["ctrl+,"]);
    till.settle();
    till.press(&format!("text:{name} >> nth=0"));
    till.settle();
}

/// A main till with goods, at its page.
fn main_till(chain: &Keychain) -> TestTill {
    let new = TestTill::of_a_shop(tempfile::tempdir().unwrap(), chain, At::SignIn, |_| {});
    new.set_up();
    let mut till = TestTill::of_a_shop(new.gone(), chain, At::Till, |_| {});
    page(&mut till, "Several tills");
    till.see("Sell at several tills in one shop, without a cloud");
    till.press("role:button[Make it the main till]");
    // It says first what happens then.
    till.see("text:/It keeps everything it has.*/");
    till.settle();
    till.press("role:dialog >> role:button[Make it the main till]");
    till.see("Done. Sale OS starts again…");
    let mut till = TestTill::of_a_shop(till.gone(), chain, At::Till, |_| {});
    page(&mut till, "Several tills");
    till.see("text:/This is the main till of .*/");
    till
}

#[test]
fn a_new_till_joins_from_its_first_page() {
    let (one, two) = (Keychain::default(), Keychain::default());
    let mut main = main_till(&one);
    main.see("This one, the main till");
    main.press("role:button[Show a code]");
    main.see("text:/Good for one till, until .*/");
    let code = main
        .run(api::shop::shop_status(&main.services))
        .unwrap()
        .invitation
        .unwrap();
    main.see(&code.code);

    let mut second = TestTill::of_a_shop(tempfile::tempdir().unwrap(), &two, At::SignIn, |_| {});
    second.press("role:button[Join another till of your shop]");
    second.see("text:/On the main till: Settings.*/");
    let wrong = code.scan.replace(&code.code.replace('-', ""), "000000000000");
    assert_ne!(wrong, code.scan);
    second.fill("label:The main till's code", &wrong);
    second.press("role:button[Join]");
    second.see("text:/That code is wrong, was used already.*/");
    second.fill("label:The main till's code", &code.scan);
    second.press("role:button[Join]");
    second.see("text:/Joined .* as R02\\..*/");
    main.see("text:/.* \\(R02\\) joined the shop\\./");
    main.see("text:/.* \\(R02\\)$/");

    // The shop's people and goods are there; the page and the status say what it is.
    let mut second = TestTill::of_a_shop(second.gone(), &two, At::Till, |_| {});
    let there = second
        .run(api::sale::stock_overview(&second.services, false))
        .unwrap();
    assert!(!there.rows.is_empty());
    page(&mut second, "Several tills");
    second.see("text:/This till belongs to .*/");
    second.see("text:/Linked as R02 · All sent.*/");
    page(&mut second, "Your data");
    second.see("The shop's data is on your own tills only");
    second.see("The shop's main till");
    page(&mut second, "Cloud");
    second.see("This shop has a main till");
    // The figures of all tills, without a cloud.
    second.press("Reports");
    second.settle();
    second.see("All tills");

    // Removed there, it says so here, and sells on.
    main.press("role:button[/Remove .* \\(R02\\)/]");
    main.see("text:/It keeps what it has and goes on.*/");
    main.settle();
    main.press("role:dialog >> role:button[/Remove .* \\(R02\\)/]");
    main.until("one till is left", |till| {
        till.run(api::shop::shop_status(&till.services))
            .unwrap()
            .tills
            .len()
            == 1
    });
    let mut second = TestTill::of_a_shop(second.gone(), &two, At::Till, |_| {});
    page(&mut second, "Several tills");
    second.see("text:/The main till removed this one.*/");
    second.see("role:button[Join the main till]");
}

#[test]
fn a_till_with_goods_of_its_own_is_told_why_it_cannot_join() {
    let (one, two) = (Keychain::default(), Keychain::default());
    let main = main_till(&one);
    let code = main.run(api::shop::shop_invite(&main.services)).unwrap();
    let own = TestTill::of_a_shop(tempfile::tempdir().unwrap(), &two, At::SignIn, |_| {});
    own.set_up();
    let mut own = TestTill::of_a_shop(own.gone(), &two, At::Till, |_| {});
    page(&mut own, "Several tills");
    own.press("role:button[Join]");
    own.see("text:/What is on this till is replaced.*/");
    own.settle();
    own.fill("label:The main till's code", &code.scan);
    own.press("role:dialog >> role:button[Join]");
    own.see("text:/This till has products or sales of its own.*/");
}
