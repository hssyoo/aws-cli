use super::{markers, mask, route_markers};

fn lines(text: &str) -> Vec<(usize, bool)> {
    markers(text)
        .into_iter()
        .map(|marker| (marker.line, marker.uncategorized))
        .collect()
}

#[test]
fn every_spelling_of_a_marker_is_found_and_text_is_not() {
    let text = "\
import pytest
from pytest import mark as m
# pytest.mark.skip in a comment
'''pytest.mark.xfail in a docstring
pytest.skip()'''
reason = \"skipif(xfail)\"

@pytest.mark.skip
@m.skipif(True, reason='x')
@pytest.mark.parametrize('a', [pytest.param(1, marks=pytest.mark.xfail)])
def test():
    pytest.skip('no')
    pytest.importorskip('x')
pytestmark = [pytest.mark.native_only(route=\"which ran\")]
skips = 1
";
    assert_eq!(
        lines(text),
        [
            (8, false),
            (9, false),
            (10, false),
            (12, false),
            (13, false),
            (14, false)
        ]
    );
}

#[test]
fn a_native_only_names_its_category_or_is_uncategorized() {
    let text = "\
@pytest.mark.native_only
@pytest.mark.native_only(os.name == 'nt')
@pytest.mark.native_only(
    route='split across lines',
)
@pytest.mark.native_only ( route = 'spaced' )
@pytest.mark.native_only(reason='route=')
x = pytest.mark.native_only(route='a'), pytest.mark.native_only
";
    let found = lines(text);
    assert_eq!(
        found,
        [
            (1, true),
            (2, true),
            (3, false),
            (6, false),
            (7, true),
            (8, true)
        ]
    );
    assert_eq!(route_markers(text), 3);
}

#[test]
fn masking_keeps_lines_and_quotes() {
    let text = "a = 'x # y'  # z\nb = \"\"\"one\ntwo\"\"\"\nc = 'it\\'s'\n";
    let masked = mask(text);
    assert_eq!(masked.lines().count(), text.lines().count());
    assert_eq!(masked.lines().next(), Some("a = '     '     "));
    assert_eq!(masked.lines().nth(1), Some("b = \"\"\"   "));
    assert_eq!(masked.lines().nth(2), Some("   \"\"\""));
    assert_eq!(masked.lines().nth(3), Some("c = '     '"));
}
