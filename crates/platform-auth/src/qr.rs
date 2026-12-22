//! QR pictures for authenticator apps. They hold the secret of the second
//! factor, so they are made here and never by a service on the internet.

use serde::Serialize;

/// Light modules around the code, which readers need.
const BORDER: usize = 4;

/// A square for an SVG: `viewBox="0 0 size size"` and the `d` of one path with
/// the dark modules, on a white background.
#[derive(Clone, Serialize)]
pub struct QrPicture {
    pub size: usize,
    pub path: String,
}

pub fn qr_picture(text: &str) -> Result<QrPicture, String> {
    let code = qrcode::QrCode::new(text).map_err(|error| error.to_string())?;
    let width = code.width();
    let mut path = String::new();
    for (y, row) in code.to_colors().chunks(width).enumerate() {
        let mut x = 0;
        while x < width {
            let run = row[x..]
                .iter()
                .take_while(|module| **module == qrcode::Color::Dark)
                .count();
            if run > 0 {
                let (left, top) = (x + BORDER, y + BORDER);
                path.push_str(&format!("M{left} {top}h{run}v1h-{run}z"));
            }
            x += run.max(1);
        }
    }
    Ok(QrPicture {
        size: width + 2 * BORDER,
        path,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_path_has_the_modules_and_a_border() {
        let text = "otpauth://totp/Universus:a@example.test?secret=JBSWY3DPEHPK3PXP";
        let picture = qr_picture(text).unwrap();
        let code = qrcode::QrCode::new(text).unwrap();
        assert_eq!(picture.size, code.width() + 8);
        // The upper left corner of every code: a dark line of seven.
        assert!(picture.path.starts_with("M4 4h7v1h-7z"), "{}", picture.path);
        let drawn: usize = picture
            .path
            .split('h')
            .skip(1)
            .step_by(2)
            .map(|rest| rest.split('v').next().unwrap().parse::<usize>().unwrap())
            .sum();
        let dark = code
            .to_colors()
            .iter()
            .filter(|c| **c == qrcode::Color::Dark)
            .count();
        assert_eq!(drawn, dark);
        assert!(picture
            .path
            .bytes()
            .all(|b| b.is_ascii_digit() || b"Mhvz -".contains(&b)));
    }

    #[test]
    fn a_text_that_is_too_long_is_an_error() {
        assert!(qr_picture(&"x".repeat(5000)).is_err());
    }
}
