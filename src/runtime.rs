use std::{
    env, io, iter,
    mem::ManuallyDrop,
    panic,
    path::PathBuf,
    process,
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::{Duration, Instant, SystemTime},
};

use ratatui::{
    DefaultTerminal,
    crossterm::{
        event::{
            self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyCode, KeyEvent,
            KeyEventKind, KeyModifiers,
        },
        execute,
    },
};
use signal_hook::{
    consts::{SIGHUP, SIGINT, SIGTERM},
    iterator::Signals,
};

use crate::{
    app::{App, Effect, Input, Key},
    listing,
    memory::Memory,
    remove, view,
    walk::Walk,
};

const FRAME: Duration = Duration::from_millis(33);
const AGES: Duration = Duration::from_secs(10);

pub fn run() -> io::Result<()> {
    end_on_any_panic();
    let (sender, inputs) = mpsc::channel();
    send_signals(sender.clone())?;
    // Terminal prints an error when it is dropped, and printing panics when the window is gone.
    let mut terminal = ManuallyDrop::new(ratatui::try_init()?);
    thread::spawn({
        let sender = sender.clone();
        move || send_keys(&sender)
    });
    let result = execute!(io::stdout(), EnableBracketedPaste)
        .and_then(|()| run_app(&mut terminal, sender, &inputs));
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
        for _ in signals.forever() {
            let _ = sender.send(Input::Key(Key::Interrupt));
        }
    });
    Ok(())
}

fn send_keys(sender: &Sender<Input>) {
    loop {
        let input = match event::read() {
            Ok(Event::Key(event)) => key(event).map(Input::Key),
            Ok(Event::Paste(text)) => Some(Input::Paste(text)),
            Ok(Event::Resize(..)) => Some(Input::Resized),
            Ok(_) => None,
            Err(_) => Some(Input::Key(Key::Interrupt)),
        };
        let ends = matches!(input, Some(Input::Key(Key::Interrupt)));
        if input.is_some_and(|input| sender.send(input).is_err()) || ends {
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
) -> io::Result<()> {
    let file = Memory::file();
    let memory = file.as_deref().map(Memory::load).unwrap_or_default();
    let home = env::var_os("HOME").unwrap_or_default().into();
    let (mut app, effects) = App::new(memory, home, SystemTime::now());
    let mut hands = Hands {
        sender,
        file,
        walk: None,
    };
    for effect in effects {
        hands.perform(effect, &app);
    }
    let ended = interact(terminal, inputs, &mut app, &mut hands);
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
            pressed |= matches!(input, Input::Key(_));
            for effect in app.handle(input, SystemTime::now()) {
                if effect == Effect::Quit {
                    return Ok(());
                }
                hands.perform(effect, app);
            }
        }
        waiting_to_draw = !pressed && drawn.elapsed() < FRAME;
        if !waiting_to_draw {
            let mut whole = false;
            terminal.draw(|frame| whole = view::draw(frame, app, SystemTime::now()))?;
            app.drawn(whole, SystemTime::now());
            drawn = Instant::now();
        }
    }
}

struct Hands {
    sender: Sender<Input>,
    file: Option<PathBuf>,
    walk: Option<Walk>,
}

impl Hands {
    fn perform(&mut self, effect: Effect, app: &App) {
        let sender = self.sender.clone();
        match effect {
            Effect::StartWalk(id, path) => {
                self.walk = Some(Walk::start(path, move |report| {
                    let _ = sender.send(Input::Walk(id, report));
                }));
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
            Effect::Quit => {}
        }
    }
}
