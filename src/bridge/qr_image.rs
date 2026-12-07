// SPDX-License-Identifier: GPL-3.0-or-later
//! QR payload → module matrix, drawn by a QML `Canvas` with theme colours.

use qrcode::{Color, QrCode};

/// Side length in modules and a row-major `'1'`/`'0'` string (no quiet zone).
pub fn qr_matrix(payload: &str) -> Option<(u32, String)> {
    if payload.is_empty() {
        return None;
    }
    let code = QrCode::new(payload.as_bytes()).ok()?;
    let side = u32::try_from(code.width()).ok()?;
    let modules = code
        .to_colors()
        .into_iter()
        .map(|c| if c == Color::Dark { '1' } else { '0' })
        .collect();
    Some((side, modules))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matrix_is_square() {
        let (side, s) = qr_matrix("hello").unwrap();
        assert!(side >= 21);
        assert_eq!(s.len(), (side * side) as usize);
    }

    #[test]
    fn matrix_has_finder_pattern() {
        let (side, s) = qr_matrix("hello").unwrap();
        let side = side as usize;
        assert_eq!(&s[0..7], "1111111");
        assert_eq!(&s[side..side + 7], "1000001");
    }

    #[test]
    fn empty_payload_is_none() {
        assert!(qr_matrix("").is_none());
    }

    #[test]
    fn realistic_payload_encodes() {
        let seg = "QUJDREVGR0hJSktMTU5PUFFSU1RVVldYWVphYmNkZWZn";
        let payload = format!("2@{seg}{seg},{seg},{seg},{seg}");
        assert!(payload.len() >= 160);
        let (side, s) = qr_matrix(&payload).unwrap();
        assert_eq!(s.len(), (side * side) as usize);
    }
}
