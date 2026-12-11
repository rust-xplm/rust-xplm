use std::ffi::CString;
use std::ffi::NulError;
use std::ops::DerefMut;
use std::os::raw::{c_int, c_void};
use std::ptr::NonNull;

use crate::internal::SameThread;

use xplm_sys::*;

/// One command's SDK reference, checked non-null.
///
/// This is X-Plane's `XPLMCommandRef` - an opaque `void*` naming one command in the simulator's
/// own table - with the null case excluded where it is answered. The null is how X-Plane says "no
/// command of that name", and failing to create one is the only other answer, so every reference
/// this crate holds or hands out is one the simulator has named. X-Plane's entry points still
/// *take* the raw form, which is what [`std::ptr::NonNull::as_ptr`] on one is for.
///
/// A reference outlives every handle in this crate that can carry it: X-Plane keeps a command for
/// the life of the simulator, so dropping the [`Command`] that found one, or unregistering every
/// handler from it, leaves the reference valid - inert rather than gone. That is what lets it be a
/// value of its own - the payload of a panel-graphics touch zone, for one - and also why it stays
/// `NonNull` rather than a raw pointer: the type is neither `Send` nor `Sync`, like everything else
/// here that names a simulator object.
///
pub type CommandRef = NonNull<c_void>;

/// A command created by X-Plane or another plugin, that can be triggered
#[derive(Debug)]
pub struct Command {
    /// Never null: [`Command::find`] refuses the null that `XPLMFindCommand` answers for a name
    /// with no command behind it, so every call below hands this to X-Plane without checking it
    /// again.
    id: CommandRef,
}

impl Command {
    /// Finds a command
    ///
    /// The command should have already been created by X-Plane or another plugin.
    pub fn find(name: &str) -> Result<Self, CommandFindError> {
        let name_c = CString::new(name)?;
        // The null is X-Plane's "no command of that name", and it is turned away here rather
        // than stored, which is what lets every call below pass the reference without re-checking
        // it and what lets [`Self::id`] hand out a value that cannot be null.
        let id = unsafe { XPLMFindCommand(name_c.as_ptr()) };
        Ok(Command {
            id: NonNull::new(id).ok_or(CommandFindError::NotFound)?,
        })
    }

    /// Triggers a command once
    ///
    /// This is equivalent to pressing a button down and immediately releasing it.
    pub fn trigger(&mut self) {
        unsafe {
            XPLMCommandOnce(self.id.as_ptr());
        }
    }

    /// Starts holding down this command
    ///
    /// The command will be released when the returned hold object is dropped.
    pub fn hold_down(&mut self) -> CommandHold<'_> {
        unsafe {
            XPLMCommandBegin(self.id.as_ptr());
        }
        CommandHold { command: self }
    }

    /// Releases this command
    fn release(&mut self) {
        unsafe {
            XPLMCommandEnd(self.id.as_ptr());
        }
    }

    /// Registers a handler for this command. You must hold onto the returned
    /// struct, since the handler will be unregistered when the returned
    /// struct is dropped.
    #[must_use]
    pub fn register_handler<H: ForeignCommandHandler>(
        &self,
        before: bool,
        handler: H,
    ) -> ForeignCommandReg<H> {
        let mut data = ForeignCommandReg {
            id: self.id,
            handler: Box::new(handler),
            before,
        };
        unsafe {
            let refcon: *mut H = data.handler.deref_mut();
            XPLMRegisterCommandHandler(
                data.id.as_ptr(),
                Some(foreign_command_handler::<H>),
                data.before as c_int,
                refcon as *mut c_void,
            );
        }
        data
    }

    /// The command's SDK reference, checked non-null.
    ///
    /// `XPLMCommandRef` is an opaque `void*`, and this is that value with the null case excluded.
    /// It outlives the `Command` it came from: X-Plane keeps a command for the life of the
    /// simulator, so a reference cannot be invalidated by this handle being dropped - only by the
    /// simulator shutting down. That is what lets one travel: a panel-graphics touch zone is
    /// declared from a command found in one place and drawn in another, and needs the reference
    /// rather than the `Command` it came from.
    pub fn id(&self) -> CommandRef {
        self.id
    }
}

#[derive(Debug)]
pub struct ForeignCommandReg<H: ForeignCommandHandler> {
    /// The command this registration is against, inherited non-null from [`Command::id`].
    id: CommandRef,
    handler: Box<H>,
    before: bool,
}

impl<H: ForeignCommandHandler> Drop for ForeignCommandReg<H> {
    fn drop(&mut self) {
        unsafe {
            let arg: *mut H = self.handler.deref_mut();
            XPLMUnregisterCommandHandler(
                self.id.as_ptr(),
                Some(foreign_command_handler::<H>),
                self.before as c_int,
                arg as *mut c_void,
            );
        }
    }
}

/// Trait for things that can handle commands
pub trait ForeignCommandHandler: 'static {
    /// Called when the command begins (corresponds to a button being
    /// pressed down)
    fn command_begin(&mut self) -> bool {
        true
    }
    /// Called frequently while the command button is held down
    fn command_continue(&mut self) -> bool {
        true
    }
    /// Called when the command ends (corresponds to a button being released)
    fn command_end(&mut self) -> bool {
        true
    }
}

/// Command handler callback
unsafe extern "C" fn foreign_command_handler<H: ForeignCommandHandler>(
    _ref: XPLMCommandRef,
    phase: XPLMCommandPhase,
    refcon: *mut c_void,
) -> c_int {
    assert!(!refcon.is_null());
    let handler = refcon as *mut H;
    if phase == xplm_CommandBegin as i32 {
        (*handler).command_begin() as c_int
    } else if phase == xplm_CommandContinue as i32 {
        (*handler).command_continue() as c_int
    } else {
        (*handler).command_end() as c_int
    }
}

/// An RAII lock that keeps a command held down
///
/// The command will be released when this object is dropped.
#[derive(Debug)]
pub struct CommandHold<'a> {
    /// The command being held
    command: &'a mut Command,
}

impl Drop for CommandHold<'_> {
    fn drop(&mut self) {
        self.command.release();
    }
}

/// Errors that can occur when finding a command
#[derive(thiserror::Error, Debug)]
pub enum CommandFindError {
    /// The provided command name contained a null byte
    #[error("Null byte in command name")]
    Null(#[from] NulError),

    /// The Command could not be found
    #[error("Command not found")]
    NotFound,
}

/// Trait for things that can handle commands
pub trait CommandHandler: 'static {
    /// Called when the command begins (corresponds to a button being pressed down)
    fn command_begin(&mut self) {}
    /// Called frequently while the command button is held down
    fn command_continue(&mut self) {}
    /// Called when the command ends (corresponds to a button being released)
    fn command_end(&mut self) {}
}

/// A command created by this plugin that can be triggered by other components
pub struct OwnedCommand {
    /// The heap-allocated data
    data: Box<OwnedCommandData>,
    /// The handler callback, used to unregister
    callback: XPLMCommandCallback_f,
    // Debug-build guard: this handle's release must run on the thread that
    // created it. See `internal::SameThread`.
    created_on: SameThread,
}

impl OwnedCommand {
    /// Creates a new command with a provided name and description,
    /// or finds an existing command
    ///
    /// In either case, the command will trigger the provided handler.
    pub fn new<H: CommandHandler>(
        name: &str,
        description: &str,
        handler: H,
    ) -> Result<Self, CommandCreateError> {
        let mut data = Box::new(OwnedCommandData::new(name, description, handler)?);
        let data_ptr: *mut OwnedCommandData = data.deref_mut();
        unsafe {
            XPLMRegisterCommandHandler(
                data.id.as_ptr(),
                Some(command_handler::<H>),
                1,
                data_ptr as *mut c_void,
            );
        }
        Ok(OwnedCommand {
            data,
            callback: Some(command_handler::<H>),
            created_on: SameThread::capture(),
        })
    }

    /// The command's SDK reference, checked non-null - the same value [`Command::id`] answers
    /// with, for a command this plugin created rather than found.
    ///
    /// Unregistering this `OwnedCommand` takes the plugin's handler away; it does not destroy the
    /// command, which X-Plane keeps for the life of the simulator, so a reference handed to
    /// something else stays good. The one thing it stops doing is what this plugin's handler was
    /// for.
    pub fn id(&self) -> CommandRef {
        self.data.id
    }
}

impl Drop for OwnedCommand {
    fn drop(&mut self) {
        self.created_on
            .assert_same("command::OwnedCommand (XPLMUnregisterCommandHandler)");
        let data_ptr: *mut OwnedCommandData = self.data.deref_mut();
        unsafe {
            XPLMUnregisterCommandHandler(
                self.data.id.as_ptr(),
                self.callback,
                1,
                data_ptr as *mut c_void,
            );
        }
    }
}

/// Data for an owned command, used as a refcon
struct OwnedCommandData {
    /// Never null: the creator refuses the null answer, so the register and unregister calls
    /// below pass the reference without checking it.
    id: CommandRef,
    /// The handler
    handler: Box<dyn CommandHandler>,
}

impl OwnedCommandData {
    pub fn new<H: CommandHandler>(
        name: &str,
        description: &str,
        handler: H,
    ) -> Result<Self, CommandCreateError> {
        let name_c = CString::new(name)?;
        let description_c = CString::new(description)?;

        // X-Plane documents no failure for this call - "if the command already exists, the
        // existing command reference is returned" - so a null is a case nothing explains. It is
        // still the case the type cannot store, and refusing the command is the honest answer to
        // a simulator that would not name one.
        let id = unsafe { XPLMCreateCommand(name_c.as_ptr(), description_c.as_ptr()) };
        Ok(OwnedCommandData {
            id: NonNull::new(id).ok_or(CommandCreateError::CreateFailed)?,
            handler: Box::new(handler),
        })
    }
}

/// Command handler callback
unsafe extern "C" fn command_handler<H: CommandHandler>(
    _: XPLMCommandRef,
    phase: XPLMCommandPhase,
    refcon: *mut c_void,
) -> c_int {
    let data = refcon as *mut OwnedCommandData;
    let handler: *mut dyn CommandHandler = (*data).handler.deref_mut();
    let handler = handler as *mut H;
    if phase == xplm_CommandBegin as i32 {
        (*handler).command_begin();
    } else if phase == xplm_CommandContinue as i32 {
        (*handler).command_continue();
    } else if phase == xplm_CommandEnd as i32 {
        (*handler).command_end();
    }
    // Prevent other components from handling this equivalent
    0
}

/// Errors that can occur when creating a Command
#[derive(thiserror::Error, Debug)]
pub enum CommandCreateError {
    /// The provided Command name contained a null byte
    #[error("Null byte in Command name")]
    Null(#[from] NulError),

    /// The Command exists already
    #[deprecated(note = "commands persist between plugin reload - not an error if already exists")]
    #[error("Command exists already")]
    Exists,

    /// `XPLMCreateCommand` answered no command at all. X-Plane states no failure for the call, so
    /// the message names it and stops there - the same shape `panel`'s error type uses for a
    /// creation that answered null.
    #[error("XPLMCreateCommand did not create the command")]
    CreateFailed,
}
