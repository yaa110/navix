use zepix_vte::parser::ParserState;

use crate::term::{
    TerminalGrid,
    vte::{handler::TermHandler, state::SemanticZone},
};

#[test]
fn test_osc_133_semantic_prompts() {
    let grid = TerminalGrid::new(80, 24, 10.0, 20.0, 100);
    let mut handler = TermHandler::new(grid);
    let mut state = ParserState::default();

    // Parse prompt start: \x1b]133;A\x07
    state = zepix_vte::parse(&state, b"\x1b]133;A\x07", &mut handler);
    assert_eq!(handler.shell.semantic_zones.len(), 1);
    assert_eq!(
        handler.shell.semantic_zones[0],
        (0, SemanticZone::PromptStart)
    );

    // Parse command start: \x1b]133;B\x07
    state = zepix_vte::parse(&state, b"\x1b]133;B\x07", &mut handler);
    assert_eq!(handler.shell.semantic_zones.len(), 2);
    assert_eq!(
        handler.shell.semantic_zones[1],
        (0, SemanticZone::CommandStart)
    );

    // Parse command executed: \x1b]133;C\x07
    state = zepix_vte::parse(&state, b"\x1b]133;C\x07", &mut handler);
    assert_eq!(handler.shell.semantic_zones.len(), 3);
    assert_eq!(
        handler.shell.semantic_zones[2],
        (0, SemanticZone::CommandExecuted)
    );

    // Parse command finished: \x1b]133;D\x07
    let _ = zepix_vte::parse(&state, b"\x1b]133;D\x07", &mut handler);
    assert_eq!(handler.shell.semantic_zones.len(), 4);
    assert_eq!(
        handler.shell.semantic_zones[3],
        (0, SemanticZone::CommandFinished)
    );
}
