//! The event loop of an application, which the icon needs where the system
//! itself shows it. It has to be on the main thread.

use std::time::Instant;

use tao::event::{Event, StartCause};
use tao::event_loop::{ControlFlow, EventLoop, EventLoopBuilder};

use crate::applet::{Applet, LOOK, Next};

/// An event is the id of an item that the user chose.
pub fn new() -> EventLoop<String> {
    EventLoopBuilder::with_user_event().build()
}

/// Show the applet until it ends, which ends the process.
pub fn run(events: EventLoop<String>) -> ! {
    let chosen = events.create_proxy();
    let mut applet = None;
    events.run(move |event, _, flow| {
        let result = match event {
            Event::NewEvents(StartCause::Init) => {
                let chosen = chosen.clone();
                // Sending fails only when the applet ends.
                Applet::show(move |id| drop(chosen.send_event(id))).map(|shown| {
                    applet = Some(shown);
                    Next::GoOn
                })
            }
            Event::NewEvents(StartCause::ResumeTimeReached { .. }) => {
                let result = applet.as_mut().map_or(Ok(()), Applet::tick);
                result.map(|()| Next::GoOn)
            }
            Event::UserEvent(id) => applet
                .as_ref()
                .map_or(Ok(Next::GoOn), |applet| applet.choose(id)),
            _ => return,
        };
        *flow = match result {
            Ok(Next::GoOn) => ControlFlow::WaitUntil(Instant::now() + LOOK),
            Ok(Next::End) => ControlFlow::Exit,
            Err(e) => {
                eprintln!("{e:#}");
                ControlFlow::ExitWithCode(1)
            }
        };
    })
}
