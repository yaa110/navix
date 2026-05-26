/// Represents the internal state of the VT state machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum State {
    #[default]
    Ground = 0,
    Escape = 1,
    EscapeIntermediate = 2,
    CsiEntry = 3,
    CsiParam = 4,
    CsiIntermediate = 5,
    CsiIgnore = 6,
    DcsEntry = 7,
    DcsParam = 8,
    DcsIntermediate = 9,
    DcsPassthrough = 10,
    DcsIgnore = 11,
    OscString = 12,
    SosPmApcString = 13,
}

/// Actions performed by the state machine during transitions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Action {
    Ignore = 0,
    Print = 1,
    Execute = 2,
    Clear = 3,
    Collect = 4,
    Param = 5,
    EscDispatch = 6,
    CsiDispatch = 7,
    Hook = 8,
    Put = 9,
    OscStart = 10,
    OscPut = 11,
    OscEnd = 12,
    ApcStart = 13,
    ApcPut = 14,
}
