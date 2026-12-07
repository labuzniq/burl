use std::{
    any::Any,
    collections::VecDeque,
    env,
    io::{self, Write},
    iter,
    mem::ManuallyDrop,
    panic,
    path::{Path, PathBuf},
    process,
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::{Duration, Instant, SystemTime},
};

use ratatui::{
    DefaultTerminal, Terminal,
    backend::CrosstermBackend,
    crossterm::{
        event::{
            self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyCode, KeyEvent,
            KeyEventKind, KeyModifiers,
        },
        execute,
        terminal::{Clear, ClearType, EnterAlternateScreen, enable_raw_mode},
    },
};
use signal_hook::{
    consts::{SIGHUP, SIGINT, SIGTERM},
    iterator::Signals,
};

use crate::{
    administrator::{self, Granted},
    app::{App, Effect, Input, Key},
    listing,
    memory::Memory,
    remove::{self, shown_name},
    screen,
    walk::Walk,
};

const FRAME: Duration = Duration::from_millis(33);
const AGES: Duration = Duration::from_secs(10);

pub fn run(sudo: &Path) -> io::Result<()> {
    end_on_any_panic();
    let (sender, inputs) = mpsc::channel();
    send_signals(sender.clone())?;
    // Terminal prints an error when it is dropped, and printing panics when the window is gone.
    let mut terminal = ManuallyDrop::new(ratatui::try_init()?);
    let (key_handled, handled) = mpsc::channel();
    thread::spawn({
        let sender = sender.clone();
        move || send_keys(&sender, &handled)
    });
    let result = execute!(io::stdout(), EnableBracketedPaste)
        .and_then(|()| run_app(&mut terminal, sender, &inputs, &key_handled, sudo));
    let _ = execute!(io::stdout(), DisableBracketedPaste);
    let _ = terminal.show_cursor();
    let _ = ratatui::try_restore();
    result
}

fn end_on_any_panic() {
    let print = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        let _ = execute!(io::stdout(), DisableBracketedPaste);
        print(info);
        process::exit(101);
    }));
}

fn send_signals(sender: Sender<Input>) -> io::Result<()> {
    let mut signals = Signals::new([SIGHUP, SIGINT, SIGTERM])?;
    thread::spawn(move || {
        for signal in signals.forever() {
            // In raw mode, macOS sends Ctrl-C as a key. While sudo asks for the password it sends a
            // signal, to burl too, and only sudo must end.
            if signal != SIGINT {
                let _ = sender.send(Input::Key(Key::Interrupt));
            }
        }
    });
    Ok(())
}

fn send_keys(sender: &Sender<Input>, handled: &Receiver<()>) {
    loop {
        let input = match event::read() {
            Ok(Event::Key(event)) => key(event).map(Input::Key),
            Ok(Event::Paste(text)) => Some(Input::Paste(text)),
            Ok(Event::Resize(..)) => Some(Input::Resized),
            Ok(_) => None,
            Err(_) => Some(Input::Key(Key::Interrupt)),
        };
        let is_key = matches!(input, Some(Input::Key(_)));
        if input.is_some_and(|input| sender.send(input).is_err())
            || is_key && handled.recv().is_err()
        {
            return;
        }
    }
}

fn key(event: KeyEvent) -> Option<Key> {
    if event.kind == KeyEventKind::Release {
        return None;
    }
    let control = event.modifiers.contains(KeyModifiers::CONTROL);
    match event.code {
        KeyCode::Char('c') if control => Some(Key::Interrupt),
        KeyCode::Char(char) if (event.modifiers - KeyModifiers::SHIFT).is_empty() => {
            Some(Key::Char(char))
        }
        KeyCode::Up => Some(Key::Up),
        KeyCode::Down => Some(Key::Down),
        KeyCode::Left => Some(Key::Left),
        KeyCode::Right => Some(Key::Right),
        KeyCode::Tab => Some(Key::Tab),
        KeyCode::Enter => Some(Key::Enter),
        KeyCode::Esc => Some(Key::Escape),
        KeyCode::Backspace => Some(Key::Backspace),
        _ => None,
    }
}

fn run_app(
    terminal: &mut DefaultTerminal,
    sender: Sender<Input>,
    inputs: &Receiver<Input>,
    key_handled: &Sender<()>,
    sudo: &Path,
) -> io::Result<()> {
    let file = Memory::file();
    let memory = file.as_deref().map(Memory::load).unwrap_or_default();
    let home = env::var_os("HOME").unwrap_or_default().into();
    let (mut app, effects) = App::new(memory, home, remove::is_administrator(), SystemTime::now());
    let mut hands = Hands {
        sender,
        file,
        walk: None,
        granted: None,
    };
    for effect in effects {
        hands.perform(effect, &app);
    }
    let ended = interact(terminal, inputs, key_handled, sudo, &mut app, &mut hands);
    if ended.is_err() {
        for effect in app.handle(Input::Key(Key::Interrupt), SystemTime::now()) {
            hands.perform(effect, &app);
        }
    }
    match ended {
        // This is how macOS answers when the window of the terminal was closed.
        Err(error) if error.raw_os_error() == Some(libc::EIO) => Ok(()),
        ended => ended,
    }
}

fn interact(
    terminal: &mut DefaultTerminal,
    inputs: &Receiver<Input>,
    key_handled: &Sender<()>,
    sudo: &Path,
    app: &mut App,
    hands: &mut Hands,
) -> io::Result<()> {
    let mut waiting_to_draw = true;
    let mut drawn = Instant::now();
    loop {
        let mut wait = app.next_tick(SystemTime::now()).unwrap_or(AGES);
        if waiting_to_draw {
            wait = wait.min(FRAME.saturating_sub(drawn.elapsed()));
        }
        let first = inputs.recv_timeout(wait).unwrap_or(Input::Tick);
        let mut pressed = false;
        for input in iter::once(first).chain(inputs.try_iter()) {
            let is_key = matches!(input, Input::Key(_));
            let mut effects = VecDeque::from(app.handle(input, SystemTime::now()));
            while let Some(effect) = effects.pop_front() {
                match effect {
                    Effect::Quit => return Ok(()),
                    Effect::AskAdministrator(path) => {
                        hands.granted = outside(terminal, || ask(sudo, &path))?;
                        let answer = match hands.granted {
                            Some(_) => Input::RightsGiven,
                            None => Input::RightsRefused,
                        };
                        effects.extend(app.handle(answer, SystemTime::now()));
                    }
                    effect => hands.perform(effect, app),
                }
            }
            if is_key {
                pressed = true;
                let _ = key_handled.send(());
            }
        }
        waiting_to_draw = !pressed && drawn.elapsed() < FRAME;
        if !waiting_to_draw {
            let mut whole = false;
            terminal.draw(|frame| whole = screen::draw(frame, app, SystemTime::now()))?;
            app.drawn(whole, SystemTime::now());
            drawn = Instant::now();
        }
    }
}

fn ask(sudo: &Path, path: &Path) -> Option<Granted> {
    let name = shown_name(path.as_os_str());
    let _ = writeln!(
        io::stdout(),
        "burl needs administrator rights to measure {name}.\n\
         It uses them only to measure, never to delete."
    );
    administrator::ask(sudo, &env::current_exe().ok()?, path)
}

fn outside<T>(terminal: &mut DefaultTerminal, work: impl FnOnce() -> T) -> io::Result<T> {
    while event::poll(Duration::ZERO)? {
        event::read()?;
    }
    execute!(io::stdout(), DisableBracketedPaste)?;
    terminal.show_cursor()?;
    ratatui::try_restore()?;
    let result = work();
    enable_raw_mode()?;
    execute!(
        io::stdout(),
        EnterAlternateScreen,
        EnableBracketedPaste,
        Clear(ClearType::All)
    )?;
    *terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;
    Ok(result)
}

struct Hands {
    sender: Sender<Input>,
    file: Option<PathBuf>,
    walk: Option<Box<dyn Any>>,
    granted: Option<Granted>,
}

impl Hands {
    fn perform(&mut self, effect: Effect, app: &App) {
        let sender = self.sender.clone();
        match effect {
            Effect::StartWalk(id, path) => {
                self.walk = Some(Box::new(Walk::start(path, move |report| {
                    let _ = sender.send(Input::Walk(id, report));
                })));
            }
            Effect::StartAdministratorWalk(id) => {
                let granted = self.granted.take();
                self.walk = granted.map(|granted| -> Box<dyn Any> {
                    Box::new(granted.measure(move |report| {
                        let _ = sender.send(match report {
                            Some(report) => Input::Walk(id, report),
                            None => Input::WalkBroke(id),
                        });
                    }))
                });
            }
            Effect::StopWalk => self.walk = None,
            Effect::ListDirectories(path) => {
                thread::spawn(move || {
                    let listed = listing::directories(&path);
                    let _ = sender.send(Input::Directories(path, listed));
                });
            }
            Effect::Remove(how, entry) => {
                thread::spawn(move || {
                    let _ = sender.send(Input::Removed(remove::remove(how, &entry)));
                });
            }
            Effect::SaveMemory => {
                if let Some(file) = &self.file {
                    let _ = app.memory.save(file);
                }
            }
            Effect::AskAdministrator(_) | Effect::Quit => {}
        }
    }
}
