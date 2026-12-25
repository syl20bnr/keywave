//! The switch popup of Keywave: every computer has a card, and a light carries
//! the keyboard and mouse from one to the next. Its trail is the waveform of
//! the switch sound that plays.
//!
//! Keywave shows this page in a transparent window. `protocol` has what they
//! say to each other.

// Natively only the tests run.
#![cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]

#[cfg(target_arch = "wasm32")]
mod canvas;
mod desk;
mod fit;
mod flight;
mod letters;
#[cfg(target_arch = "wasm32")]
mod name;
#[cfg(target_arch = "wasm32")]
mod page;
#[allow(dead_code, reason = "Keywave uses the rest")]
mod protocol;
mod strands;

use dioxus::prelude::*;

const SHEET: &str = "\
    html,body,#main{margin:0;height:100%;overflow:hidden;background:transparent!important}\
    #stage{position:fixed;inset:0;opacity:0;will-change:opacity,transform;user-select:none}\
    #desk{position:absolute;inset:0}\
    #light{position:absolute;inset:0;width:100%;height:100%}\
    [data-ueye-key^=name-],[data-ueye-key^=logo-]{opacity:.5}\
    @font-face{font-family:'IBM Plex Sans';font-weight:700;font-display:block;\
        src:url(IBMPlexSans-Bold.woff2) format('woff2')}\
    .keywave #desk{z-index:1}\
    .keywave [data-ueye-key^=name-]{font-family:'IBM Plex Sans','Segoe UI',sans-serif!important;\
        letter-spacing:-.01em}\
    .letters{position:absolute;inset:0;z-index:1;font-family:'IBM Plex Sans','Segoe UI',sans-serif;\
        font-weight:700;letter-spacing:-.01em;white-space:pre}\
    .letters>div{position:absolute;inset:0}\
    .letters>div>div{position:absolute}\
    .letters .glow{position:absolute;left:0;top:0;color:transparent!important;\
        text-shadow:0 0 .1em var(--glow),0 0 .3em var(--glow),0 0 .55em var(--accent),0 0 .9em var(--accent)}\
    .letters .face{display:block;position:relative;\
        text-shadow:calc(-1*var(--split,0px)) 0 var(--accent),var(--split,0px) 0 var(--split-color)}\
    .letters .full{position:absolute;left:0;top:0}\
    .keywave [data-ueye-key^=card-],.keywave [data-ueye-key^=name-]{position:relative}\
    .keywave [data-ueye-key^=logo-]{position:absolute;left:50%;top:50%;translate:-50% -50%;\
        transform:translateY(var(--hop,0))}\
    [data-ueye-key=caret]{animation:caret 1.06s steps(1) infinite}\
    @keyframes caret{0%,55%{opacity:.9}56%,100%{opacity:0}}";

fn main() {
    dioxus::launch(App);
}

#[component]
fn App() -> Element {
    let program = ueye::host::use_program(desk::Desk::default);
    #[cfg(target_arch = "wasm32")]
    {
        let program = program.clone();
        // The elements are on the page once the first view is.
        use_effect(move || page::start(program.clone()));
    }
    rsx! {
        style { {SHEET} }
        div { id: "stage", class: "keywave",
            div { id: "desk", {program.render_with_theme(|_| desk::Desk::theme())} }
            canvas { id: "light" }
        }
    }
}
