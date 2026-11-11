use crate::state::{Action, State};

const fn pack(action: Action, state: State) -> u16 {
    (action as u16) << 8 | (state as u16)
}

const STATE_COUNT: usize = 14;

pub const TRANSITIONS: [[u16; 256]; STATE_COUNT] = {
    let mut table = [[pack(Action::Ignore, State::Ground); 256]; STATE_COUNT];

    // Ground
    let mut ground = [pack(Action::Print, State::Ground); 256];
    let mut i = 0x00usize;
    while i <= 0x17 {
        ground[i] = pack(Action::Execute, State::Ground);
        i += 1;
    }
    ground[0x18] = pack(Action::Execute, State::Ground);
    ground[0x19] = pack(Action::Execute, State::Ground);
    ground[0x1a] = pack(Action::Execute, State::Ground);
    let mut i = 0x1cusize;
    while i <= 0x1f {
        ground[i] = pack(Action::Execute, State::Ground);
        i += 1;
    }
    ground[0x1b] = pack(Action::Ignore, State::Escape);
    ground[0x7f] = pack(Action::Ignore, State::Ground);
    let mut i = 0x80usize;
    while i <= 0x9a {
        ground[i] = pack(Action::Execute, State::Ground);
        i += 1;
    }
    ground[0x90] = pack(Action::Clear, State::DcsEntry);
    ground[0x98] = pack(Action::ApcStart, State::SosPmApcString);
    ground[0x9b] = pack(Action::Clear, State::CsiEntry);
    ground[0x9c] = pack(Action::Execute, State::Ground);
    ground[0x9d] = pack(Action::OscStart, State::OscString);
    ground[0x9e] = pack(Action::ApcStart, State::SosPmApcString);
    ground[0x9f] = pack(Action::ApcStart, State::SosPmApcString);
    table[State::Ground as usize] = ground;

    // Escape
    let mut escape = [pack(Action::Ignore, State::Escape); 256];
    let mut i = 0x00usize;
    while i <= 0x17 {
        escape[i] = pack(Action::Execute, State::Escape);
        i += 1;
    }
    escape[0x18] = pack(Action::Execute, State::Ground);
    escape[0x19] = pack(Action::Execute, State::Escape);
    escape[0x1a] = pack(Action::Execute, State::Ground);
    let mut i = 0x1cusize;
    while i <= 0x1f {
        escape[i] = pack(Action::Execute, State::Escape);
        i += 1;
    }
    let mut i = 0x20usize;
    while i <= 0x2f {
        escape[i] = pack(Action::Collect, State::EscapeIntermediate);
        i += 1;
    }
    let mut i = 0x30usize;
    while i <= 0x4f {
        escape[i] = pack(Action::EscDispatch, State::Ground);
        i += 1;
    }
    escape[0x50] = pack(Action::Clear, State::DcsEntry);
    let mut i = 0x51usize;
    while i <= 0x57 {
        escape[i] = pack(Action::EscDispatch, State::Ground);
        i += 1;
    }
    escape[0x58] = pack(Action::ApcStart, State::SosPmApcString);
    escape[0x59] = pack(Action::EscDispatch, State::Ground);
    escape[0x5a] = pack(Action::EscDispatch, State::Ground);
    escape[0x5b] = pack(Action::Clear, State::CsiEntry);
    escape[0x5c] = pack(Action::EscDispatch, State::Ground);
    escape[0x5d] = pack(Action::OscStart, State::OscString);
    escape[0x5e] = pack(Action::ApcStart, State::SosPmApcString);
    escape[0x5f] = pack(Action::ApcStart, State::SosPmApcString);
    let mut i = 0x60usize;
    while i <= 0x7e {
        escape[i] = pack(Action::EscDispatch, State::Ground);
        i += 1;
    }
    escape[0x7f] = pack(Action::Ignore, State::Escape);
    table[State::Escape as usize] = escape;

    // EscapeIntermediate
    let mut escape_interm = [pack(Action::Ignore, State::EscapeIntermediate); 256];
    let mut i = 0x00usize;
    while i <= 0x17 {
        escape_interm[i] = pack(Action::Execute, State::EscapeIntermediate);
        i += 1;
    }
    escape_interm[0x18] = pack(Action::Execute, State::Ground);
    escape_interm[0x19] = pack(Action::Execute, State::EscapeIntermediate);
    escape_interm[0x1a] = pack(Action::Execute, State::Ground);
    let mut i = 0x1cusize;
    while i <= 0x1f {
        escape_interm[i] = pack(Action::Execute, State::EscapeIntermediate);
        i += 1;
    }
    let mut i = 0x20usize;
    while i <= 0x2f {
        escape_interm[i] = pack(Action::Collect, State::EscapeIntermediate);
        i += 1;
    }
    let mut i = 0x30usize;
    while i <= 0x7e {
        escape_interm[i] = pack(Action::EscDispatch, State::Ground);
        i += 1;
    }
    escape_interm[0x7f] = pack(Action::Ignore, State::EscapeIntermediate);
    table[State::EscapeIntermediate as usize] = escape_interm;

    // CsiEntry
    let mut csi_entry = [pack(Action::Ignore, State::CsiEntry); 256];
    let mut i = 0x00usize;
    while i <= 0x17 {
        csi_entry[i] = pack(Action::Execute, State::CsiEntry);
        i += 1;
    }
    csi_entry[0x18] = pack(Action::Execute, State::Ground);
    csi_entry[0x19] = pack(Action::Execute, State::CsiEntry);
    csi_entry[0x1a] = pack(Action::Execute, State::Ground);
    let mut i = 0x1cusize;
    while i <= 0x1f {
        csi_entry[i] = pack(Action::Execute, State::CsiEntry);
        i += 1;
    }
    let mut i = 0x20usize;
    while i <= 0x2f {
        csi_entry[i] = pack(Action::Collect, State::CsiIntermediate);
        i += 1;
    }
    let mut i = 0x30usize;
    while i <= 0x39 {
        csi_entry[i] = pack(Action::Param, State::CsiParam);
        i += 1;
    }
    csi_entry[0x3a] = pack(Action::Param, State::CsiParam);
    csi_entry[0x3b] = pack(Action::Param, State::CsiParam);
    let mut i = 0x3cusize;
    while i <= 0x3f {
        csi_entry[i] = pack(Action::Collect, State::CsiParam);
        i += 1;
    }
    let mut i = 0x40usize;
    while i <= 0x7e {
        csi_entry[i] = pack(Action::CsiDispatch, State::Ground);
        i += 1;
    }
    csi_entry[0x7f] = pack(Action::Ignore, State::CsiEntry);
    table[State::CsiEntry as usize] = csi_entry;

    // CsiParam
    let mut csi_param = [pack(Action::Ignore, State::CsiParam); 256];
    let mut i = 0x00usize;
    while i <= 0x17 {
        csi_param[i] = pack(Action::Execute, State::CsiParam);
        i += 1;
    }
    csi_param[0x18] = pack(Action::Execute, State::Ground);
    csi_param[0x19] = pack(Action::Execute, State::CsiParam);
    csi_param[0x1a] = pack(Action::Execute, State::Ground);
    let mut i = 0x1cusize;
    while i <= 0x1f {
        csi_param[i] = pack(Action::Execute, State::CsiParam);
        i += 1;
    }
    let mut i = 0x20usize;
    while i <= 0x2f {
        csi_param[i] = pack(Action::Collect, State::CsiIntermediate);
        i += 1;
    }
    let mut i = 0x30usize;
    while i <= 0x39 {
        csi_param[i] = pack(Action::Param, State::CsiParam);
        i += 1;
    }
    csi_param[0x3a] = pack(Action::Param, State::CsiParam);
    csi_param[0x3b] = pack(Action::Param, State::CsiParam);
    let mut i = 0x3cusize;
    while i <= 0x3f {
        csi_param[i] = pack(Action::Ignore, State::CsiIgnore);
        i += 1;
    }
    let mut i = 0x40usize;
    while i <= 0x7e {
        csi_param[i] = pack(Action::CsiDispatch, State::Ground);
        i += 1;
    }
    csi_param[0x7f] = pack(Action::Ignore, State::CsiParam);
    table[State::CsiParam as usize] = csi_param;

    // CsiIntermediate
    let mut csi_interm = [pack(Action::Ignore, State::CsiIntermediate); 256];
    let mut i = 0x00usize;
    while i <= 0x17 {
        csi_interm[i] = pack(Action::Execute, State::CsiIntermediate);
        i += 1;
    }
    csi_interm[0x18] = pack(Action::Execute, State::Ground);
    csi_interm[0x19] = pack(Action::Execute, State::CsiIntermediate);
    csi_interm[0x1a] = pack(Action::Execute, State::Ground);
    let mut i = 0x1cusize;
    while i <= 0x1f {
        csi_interm[i] = pack(Action::Execute, State::CsiIntermediate);
        i += 1;
    }
    let mut i = 0x20usize;
    while i <= 0x2f {
        csi_interm[i] = pack(Action::Collect, State::CsiIntermediate);
        i += 1;
    }
    let mut i = 0x30usize;
    while i <= 0x3f {
        csi_interm[i] = pack(Action::Ignore, State::CsiIgnore);
        i += 1;
    }
    let mut i = 0x40usize;
    while i <= 0x7e {
        csi_interm[i] = pack(Action::CsiDispatch, State::Ground);
        i += 1;
    }
    csi_interm[0x7f] = pack(Action::Ignore, State::CsiIntermediate);
    table[State::CsiIntermediate as usize] = csi_interm;

    // CsiIgnore
    let mut csi_ignore = [pack(Action::Ignore, State::CsiIgnore); 256];
    let mut i = 0x00usize;
    while i <= 0x17 {
        csi_ignore[i] = pack(Action::Execute, State::CsiIgnore);
        i += 1;
    }
    csi_ignore[0x18] = pack(Action::Execute, State::Ground);
    csi_ignore[0x19] = pack(Action::Execute, State::CsiIgnore);
    csi_ignore[0x1a] = pack(Action::Execute, State::Ground);
    let mut i = 0x1cusize;
    while i <= 0x1f {
        csi_ignore[i] = pack(Action::Execute, State::CsiIgnore);
        i += 1;
    }
    let mut i = 0x20usize;
    while i <= 0x3f {
        csi_ignore[i] = pack(Action::Ignore, State::CsiIgnore);
        i += 1;
    }
    let mut i = 0x40usize;
    while i <= 0x7e {
        csi_ignore[i] = pack(Action::Ignore, State::Ground);
        i += 1;
    }
    csi_ignore[0x7f] = pack(Action::Ignore, State::CsiIgnore);
    table[State::CsiIgnore as usize] = csi_ignore;

    // DcsEntry
    let mut dcs_entry = [pack(Action::Ignore, State::DcsEntry); 256];
    let mut i = 0x20usize;
    while i <= 0x2f {
        dcs_entry[i] = pack(Action::Collect, State::DcsIntermediate);
        i += 1;
    }
    let mut i = 0x30usize;
    while i <= 0x39 {
        dcs_entry[i] = pack(Action::Param, State::DcsParam);
        i += 1;
    }
    dcs_entry[0x3a] = pack(Action::Param, State::DcsParam);
    dcs_entry[0x3b] = pack(Action::Param, State::DcsParam);
    let mut i = 0x3cusize;
    while i <= 0x3f {
        dcs_entry[i] = pack(Action::Collect, State::DcsParam);
        i += 1;
    }
    let mut i = 0x40usize;
    while i <= 0x7e {
        dcs_entry[i] = pack(Action::Hook, State::DcsPassthrough);
        i += 1;
    }
    table[State::DcsEntry as usize] = dcs_entry;

    // DcsParam
    let mut dcs_param = [pack(Action::Ignore, State::DcsParam); 256];
    let mut i = 0x20usize;
    while i <= 0x2f {
        dcs_param[i] = pack(Action::Collect, State::DcsIntermediate);
        i += 1;
    }
    let mut i = 0x30usize;
    while i <= 0x39 {
        dcs_param[i] = pack(Action::Param, State::DcsParam);
        i += 1;
    }
    dcs_param[0x3a] = pack(Action::Param, State::DcsParam);
    dcs_param[0x3b] = pack(Action::Param, State::DcsParam);
    let mut i = 0x3cusize;
    while i <= 0x3f {
        dcs_param[i] = pack(Action::Ignore, State::DcsIgnore);
        i += 1;
    }
    let mut i = 0x40usize;
    while i <= 0x7e {
        dcs_param[i] = pack(Action::Hook, State::DcsPassthrough);
        i += 1;
    }
    table[State::DcsParam as usize] = dcs_param;

    // DcsIntermediate
    let mut dcs_interm = [pack(Action::Ignore, State::DcsIntermediate); 256];
    let mut i = 0x20usize;
    while i <= 0x2f {
        dcs_interm[i] = pack(Action::Collect, State::DcsIntermediate);
        i += 1;
    }
    let mut i = 0x30usize;
    while i <= 0x3f {
        dcs_interm[i] = pack(Action::Ignore, State::DcsIgnore);
        i += 1;
    }
    let mut i = 0x40usize;
    while i <= 0x7e {
        dcs_interm[i] = pack(Action::Hook, State::DcsPassthrough);
        i += 1;
    }
    table[State::DcsIntermediate as usize] = dcs_interm;

    // DcsPassthrough
    let mut dcs_passthrough = [pack(Action::Ignore, State::DcsPassthrough); 256];
    let mut i = 0x00usize;
    while i <= 0x17 {
        dcs_passthrough[i] = pack(Action::Put, State::DcsPassthrough);
        i += 1;
    }
    dcs_passthrough[0x19] = pack(Action::Put, State::DcsPassthrough);
    let mut i = 0x1cusize;
    while i <= 0x7e {
        dcs_passthrough[i] = pack(Action::Put, State::DcsPassthrough);
        i += 1;
    }
    dcs_passthrough[0x7f] = pack(Action::Ignore, State::DcsPassthrough);
    table[State::DcsPassthrough as usize] = dcs_passthrough;

    // DcsIgnore
    let mut dcs_ignore = [pack(Action::Ignore, State::DcsIgnore); 256];
    let mut i = 0x00usize;
    while i <= 0x17 {
        dcs_ignore[i] = pack(Action::Execute, State::DcsIgnore);
        i += 1;
    }
    dcs_ignore[0x18] = pack(Action::Execute, State::Ground);
    dcs_ignore[0x19] = pack(Action::Execute, State::DcsIgnore);
    dcs_ignore[0x1a] = pack(Action::Execute, State::Ground);
    let mut i = 0x1cusize;
    while i <= 0x1f {
        dcs_ignore[i] = pack(Action::Execute, State::DcsIgnore);
        i += 1;
    }
    let mut i = 0x20usize;
    while i <= 0x3f {
        dcs_ignore[i] = pack(Action::Ignore, State::DcsIgnore);
        i += 1;
    }
    let mut i = 0x40usize;
    while i <= 0x7e {
        dcs_ignore[i] = pack(Action::Ignore, State::Ground);
        i += 1;
    }
    dcs_ignore[0x7f] = pack(Action::Ignore, State::DcsIgnore);
    table[State::DcsIgnore as usize] = dcs_ignore;

    // OscString
    let mut osc_string = [pack(Action::OscPut, State::OscString); 256];
    let mut i = 0x00usize;
    while i <= 0x06 {
        osc_string[i] = pack(Action::Ignore, State::OscString);
        i += 1;
    }
    osc_string[0x07] = pack(Action::OscEnd, State::Ground);
    let mut i = 0x08usize;
    while i <= 0x17 {
        osc_string[i] = pack(Action::Ignore, State::OscString);
        i += 1;
    }
    osc_string[0x18] = pack(Action::OscEnd, State::Ground);
    osc_string[0x19] = pack(Action::Ignore, State::OscString);
    osc_string[0x1a] = pack(Action::OscEnd, State::Ground);
    let mut i = 0x1cusize;
    while i <= 0x1f {
        osc_string[i] = pack(Action::Ignore, State::OscString);
        i += 1;
    }
    osc_string[0x7f] = pack(Action::Ignore, State::OscString);
    table[State::OscString as usize] = osc_string;

    // SosPmApcString
    let mut sos_pm_apc = [pack(Action::ApcPut, State::SosPmApcString); 256];
    sos_pm_apc[0x7f] = pack(Action::Ignore, State::SosPmApcString);
    table[State::SosPmApcString as usize] = sos_pm_apc;

    table
};

pub const fn u8_to_state(n: u8) -> State {
    match n {
        0 => State::Ground,
        1 => State::Escape,
        2 => State::EscapeIntermediate,
        3 => State::CsiEntry,
        4 => State::CsiParam,
        5 => State::CsiIntermediate,
        6 => State::CsiIgnore,
        7 => State::DcsEntry,
        8 => State::DcsParam,
        9 => State::DcsIntermediate,
        10 => State::DcsPassthrough,
        11 => State::DcsIgnore,
        12 => State::OscString,
        13 => State::SosPmApcString,
        _ => State::Ground,
    }
}
