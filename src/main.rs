use gpui::*;

const VERSION: &str = env!("CARGO_PKG_VERSION");

struct Hello;

impl Render for Hello {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().child("Hello, GPUI")
    }
}

fn main() {
    // Answer the CLI flags before touching the windowing stack: `--version`
    // must work on a headless box (CI, ssh), where opening a window panics.
    match std::env::args().nth(1).as_deref() {
        Some("--version") | Some("-V") => {
            println!("osdrive {VERSION}");
            return;
        }
        Some("--help") | Some("-h") => {
            println!(
                "osdrive {VERSION}\n\nUsage:\n  osdrive                show the window\n  osdrive --version      print version and exit\n  osdrive --help         this text"
            );
            return;
        }
        _ => {}
    }

    Application::new().run(|cx: &mut App| {
        match cx.open_window(WindowOptions::default(), |_window, cx| cx.new(|_| Hello)) {
            Ok(_) => {}
            Err(err) => {
                // No display (headless/CI) or no GPU: say so instead of panicking.
                eprintln!("osdrive: could not open a window: {err}");
                eprintln!("osdrive: a Wayland/X11 session with a Vulkan driver is required for the GUI.");
                std::process::exit(1);
            }
        }
    });
}
