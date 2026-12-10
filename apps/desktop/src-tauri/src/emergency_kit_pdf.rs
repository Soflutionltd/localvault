//! Pure-Rust vector PDF 1.4 generator for the LocalVault A4 Emergency Kit.
//!
//! Uses only standard PDF Type 1 fonts (`/WinAnsiEncoding` for full French typography)
//! and vector drawing primitives (including a razor-sharp vector QR code via `qrcode`),
//! requiring zero external binaries or extra dependencies.

use std::fmt::Write as _;

use qrcode::{Color, QrCode};

const PAGE_W: f32 = 595.28;
const PAGE_H: f32 = 841.89;
const MARGIN: f32 = 42.0;
const CONTENT_W: f32 = PAGE_W - MARGIN * 2.0;

pub struct EmergencyKitData<'a> {
    pub profile_name: &'a str,
    pub profile_email: &'a str,
    pub recovery_code: &'a str,
    pub created_date_fr: &'a str,
    pub vault_path: &'a str,
    pub sync_folder_path: &'a str,
    pub guardians: &'a [(String, String)],
}

/// Converts a UTF-8 string into a PDF literal string encoded in WinAnsiEncoding.
fn encode_pdf_string(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() + 4);
    out.push(b'(');
    for ch in text.chars() {
        let byte: u8 = match ch {
            '\u{0020}'..='\u{007E}' => ch as u8,
            '\u{00A0}'..='\u{00FF}' => ch as u8,
            '€' => 0x80,
            '…' => 0x85,
            'Œ' => 0x8C,
            '‘' => 0x91,
            '’' => 0x92,
            '“' => 0x93,
            '”' => 0x94,
            '•' => 0x95,
            '–' => 0x96,
            '—' => 0x97,
            'œ' => 0x9C,
            '\t' => b' ',
            _ => b'?',
        };
        match byte {
            b'(' | b')' | b'\\' => {
                out.push(b'\\');
                out.push(byte);
            }
            0x20..=0x7E => out.push(byte),
            _ => {
                // Octal escape guarantees clean 7-bit PDF content stream bytes.
                out.push(b'\\');
                out.push(b'0' + ((byte >> 6) & 7));
                out.push(b'0' + ((byte >> 3) & 7));
                out.push(b'0' + (byte & 7));
            }
        }
    }
    out.push(b')');
    out
}

fn pdf_y(top: f32) -> f32 {
    PAGE_H - top
}

struct PdfCanvas {
    ops: Vec<u8>,
}

impl PdfCanvas {
    fn new() -> Self {
        Self {
            ops: Vec::with_capacity(16 * 1024),
        }
    }

    fn cmd(&mut self, s: &str) {
        self.ops.extend_from_slice(s.as_bytes());
        self.ops.push(b'\n');
    }

    fn fill_rgb(&mut self, r: f32, g: f32, b: f32) {
        let mut buf = String::new();
        let _ = write!(buf, "{r:.3} {g:.3} {b:.3} rg");
        self.cmd(&buf);
    }

    fn stroke_rgb(&mut self, r: f32, g: f32, b: f32) {
        let mut buf = String::new();
        let _ = write!(buf, "{r:.3} {g:.3} {b:.3} RG");
        self.cmd(&buf);
    }

    fn line_width(&mut self, w: f32) {
        let mut buf = String::new();
        let _ = write!(buf, "{w:.2} w");
        self.cmd(&buf);
    }

    fn fill_rect(&mut self, x: f32, top: f32, w: f32, h: f32) {
        let y = pdf_y(top + h);
        let mut buf = String::new();
        let _ = write!(buf, "{x:.2} {y:.2} {w:.2} {h:.2} re f");
        self.cmd(&buf);
    }

    fn rounded_rect(&mut self, x: f32, top: f32, w: f32, h: f32, r: f32, op: &str) {
        let y0 = pdf_y(top + h);
        let y1 = pdf_y(top);
        let x0 = x;
        let x1 = x + w;
        let r = r.min(w * 0.5).min(h * 0.5);
        let k = r * 0.552_284_75;
        let mut buf = String::new();
        let _ = writeln!(buf, "{:.2} {:.2} m", x0 + r, y0);
        let _ = writeln!(buf, "{:.2} {:.2} l", x1 - r, y0);
        let _ = writeln!(
            buf,
            "{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c",
            x1 - r + k,
            y0,
            x1,
            y0 + r - k,
            x1,
            y0 + r
        );
        let _ = writeln!(buf, "{:.2} {:.2} l", x1, y1 - r);
        let _ = writeln!(
            buf,
            "{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c",
            x1,
            y1 - r + k,
            x1 - r + k,
            y1,
            x1 - r,
            y1
        );
        let _ = writeln!(buf, "{:.2} {:.2} l", x0 + r, y1);
        let _ = writeln!(
            buf,
            "{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c",
            x0 + r - k,
            y1,
            x0,
            y1 - r + k,
            x0,
            y1 - r
        );
        let _ = writeln!(buf, "{:.2} {:.2} l", x0, y0 + r);
        let _ = writeln!(
            buf,
            "{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c",
            x0,
            y0 + r - k,
            x0 + r - k,
            y0,
            x0 + r,
            y0
        );
        let _ = write!(buf, "h {op}");
        self.cmd(&buf);
    }

    fn dashed_line(&mut self, x0: f32, top: f32, x1: f32) {
        let y = pdf_y(top);
        let mut buf = String::new();
        let _ = writeln!(buf, "q [3 3] 0 d");
        let _ = writeln!(buf, "{x0:.2} {y:.2} m {x1:.2} {y:.2} l S");
        let _ = write!(buf, "Q");
        self.cmd(&buf);
    }

    fn solid_line(&mut self, x0: f32, top: f32, x1: f32) {
        let y = pdf_y(top);
        let mut buf = String::new();
        let _ = write!(buf, "{x0:.2} {y:.2} m {x1:.2} {y:.2} l S");
        self.cmd(&buf);
    }

    fn text(&mut self, font: &str, size: f32, x: f32, baseline_top: f32, content: &str) {
        let y = pdf_y(baseline_top);
        let mut prefix = String::new();
        let _ = write!(prefix, "BT /{font} {size:.2} Tf 1 0 0 1 {x:.2} {y:.2} Tm ");
        self.ops.extend_from_slice(prefix.as_bytes());
        self.ops.extend_from_slice(&encode_pdf_string(content));
        self.ops.extend_from_slice(b" Tj ET\n");
    }

    fn draw_qr(&mut self, data: &str, x: f32, top: f32, box_size: f32) -> Result<(), String> {
        let code = QrCode::new(data.as_bytes()).map_err(|err| err.to_string())?;
        let modules = code.width();
        let quiet = 3usize;
        let total_cells = (modules + quiet * 2) as f32;
        let cell = box_size / total_cells;

        // White rounded frame around QR
        self.fill_rgb(1.0, 1.0, 1.0);
        self.stroke_rgb(0.84, 0.87, 0.91);
        self.line_width(0.8);
        self.rounded_rect(x, top, box_size, box_size, 8.0, "B");

        // Crisp vector dark modules
        self.fill_rgb(0.07, 0.09, 0.15);
        for row in 0..modules {
            for col in 0..modules {
                if code[(col, row)] == Color::Dark {
                    let rx = x + (col + quiet) as f32 * cell;
                    let rtop = top + (row + quiet) as f32 * cell;
                    self.fill_rect(rx, rtop, cell + 0.08, cell + 0.08);
                }
            }
        }
        Ok(())
    }
}

/// Simple word-wrapper for standard Helvetica lines.
fn wrap_text(input: &str, max_chars: usize) -> Vec<String> {
    let mut lines = Vec::new();
    for para in input.lines() {
        let mut current = String::new();
        for word in para.split_whitespace() {
            if current.is_empty() {
                if word.chars().count() > max_chars {
                    let mut chunk = String::new();
                    for ch in word.chars() {
                        chunk.push(ch);
                        if chunk.chars().count() >= max_chars {
                            lines.push(std::mem::take(&mut chunk));
                        }
                    }
                    if !chunk.is_empty() {
                        current = chunk;
                    }
                } else {
                    current.push_str(word);
                }
            } else if current.chars().count() + 1 + word.chars().count() <= max_chars {
                current.push(' ');
                current.push_str(word);
            } else {
                lines.push(std::mem::take(&mut current));
                current.push_str(word);
            }
        }
        if !current.is_empty() {
            lines.push(current);
        }
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

fn truncate_middle(input: &str, max_chars: usize) -> String {
    let count = input.chars().count();
    if count <= max_chars || max_chars < 10 {
        return input.to_string();
    }
    let keep = (max_chars - 3) / 2;
    let start: String = input.chars().take(keep).collect();
    let end: String = input.chars().skip(count.saturating_sub(keep)).collect();
    format!("{start}...{end}")
}

/// Builds a complete, standalone A4 PDF 1.4 Emergency Kit document.
pub fn build_emergency_kit_pdf(data: &EmergencyKitData<'_>) -> Result<Vec<u8>, String> {
    let mut c = PdfCanvas::new();

    // Soft top brand banner
    c.fill_rgb(0.102, 0.427, 1.0); // #1A6DFF
    c.fill_rect(0.0, 0.0, PAGE_W, 8.0);

    // Header block
    let mut cursor = 34.0;
    // Brand mark square (vector lock shield)
    c.fill_rgb(0.102, 0.427, 1.0);
    c.rounded_rect(MARGIN, cursor, 34.0, 34.0, 9.0, "f");
    c.fill_rgb(1.0, 1.0, 1.0);
    c.text("F2", 16.0, MARGIN + 8.5, cursor + 23.0, "LV");

    c.fill_rgb(0.067, 0.094, 0.153);
    c.text("F2", 20.0, MARGIN + 46.0, cursor + 15.0, "Kit d'urgence LocalVault");
    c.fill_rgb(0.39, 0.45, 0.54);
    c.text(
        "F1",
        9.5,
        MARGIN + 46.0,
        cursor + 30.0,
        "Coffre-fort 100 % local · Chiffrement de bout en bout · Sans serveur",
    );

    // Top-right badge pill
    let pill_w = 138.0;
    let pill_x = PAGE_W - MARGIN - pill_w;
    c.fill_rgb(0.93, 0.96, 1.0);
    c.stroke_rgb(0.75, 0.86, 1.0);
    c.line_width(0.8);
    c.rounded_rect(pill_x, cursor + 5.0, pill_w, 22.0, 11.0, "B");
    c.fill_rgb(0.09, 0.36, 0.85);
    c.text("F2", 8.2, pill_x + 12.0, cursor + 19.0, "À CONSERVER EN LIEU SÛR");

    cursor += 48.0;
    c.stroke_rgb(0.88, 0.91, 0.94);
    c.line_width(1.0);
    c.solid_line(MARGIN, cursor, PAGE_W - MARGIN);
    cursor += 16.0;

    // Card 1: Compte local
    let card1_h = 92.0;
    c.fill_rgb(0.976, 0.984, 0.992);
    c.stroke_rgb(0.84, 0.88, 0.92);
    c.line_width(0.9);
    c.rounded_rect(MARGIN, cursor, CONTENT_W, card1_h, 10.0, "B");

    c.fill_rgb(0.09, 0.36, 0.85);
    c.text("F2", 9.0, MARGIN + 16.0, cursor + 18.0, "INFORMATIONS DU COMPTE LOCAL");

    let profile_display = if data.profile_name.trim().is_empty() {
        "Compte personnel"
    } else {
        data.profile_name.trim()
    };
    let email_display = if data.profile_email.trim().is_empty() {
        "Non renseignée (modifiable dans Réglages > Mon compte)"
    } else {
        data.profile_email.trim()
    };

    let col1_x = MARGIN + 16.0;
    let col2_x = MARGIN + 275.0;

    c.fill_rgb(0.42, 0.47, 0.55);
    c.text("F1", 8.5, col1_x, cursor + 36.0, "Titulaire");
    c.text("F1", 8.5, col2_x, cursor + 36.0, "Date de création du kit");
    c.fill_rgb(0.07, 0.09, 0.15);
    c.text("F2", 10.5, col1_x, cursor + 50.0, &truncate_middle(profile_display, 36));
    c.text("F2", 10.5, col2_x, cursor + 50.0, data.created_date_fr);

    c.fill_rgb(0.42, 0.47, 0.55);
    c.text("F1", 8.5, col1_x, cursor + 67.0, "Adresse e-mail");
    c.text("F1", 8.5, col2_x, cursor + 67.0, "Coffre local");
    c.fill_rgb(0.07, 0.09, 0.15);
    c.text("F1", 10.0, col1_x, cursor + 81.0, &truncate_middle(email_display, 40));
    c.text(
        "F1",
        9.0,
        col2_x,
        cursor + 81.0,
        &truncate_middle(data.vault_path.trim(), 38),
    );

    cursor += card1_h + 14.0;

    // Card 2: Clé de récupération 160 bits + QR Code
    let card2_h = 158.0;
    c.fill_rgb(0.953, 0.973, 1.0);
    c.stroke_rgb(0.102, 0.427, 1.0);
    c.line_width(1.3);
    c.rounded_rect(MARGIN, cursor, CONTENT_W, card2_h, 10.0, "B");

    let qr_size = 116.0;
    let qr_x = MARGIN + CONTENT_W - qr_size - 16.0;
    let qr_top = cursor + 21.0;

    c.fill_rgb(0.09, 0.36, 0.85);
    c.text(
        "F2",
        9.5,
        MARGIN + 16.0,
        cursor + 20.0,
        "CLÉ DE RÉCUPÉRATION (160 BITS)",
    );

    let code_box_w = CONTENT_W - qr_size - 46.0;
    c.fill_rgb(1.0, 1.0, 1.0);
    c.stroke_rgb(0.75, 0.84, 0.96);
    c.line_width(1.0);
    c.rounded_rect(MARGIN + 16.0, cursor + 30.0, code_box_w, 46.0, 8.0, "B");

    // Split recovery code cleanly across 2 lines if long so it stays big and readable.
    let clean_code = data.recovery_code.trim();
    let parts: Vec<&str> = clean_code.split('-').collect();
    c.fill_rgb(0.06, 0.09, 0.16);
    if parts.len() >= 6 {
        let mid = parts.len() / 2;
        let line1 = format!("{}-", parts[..mid].join("-"));
        let line2 = parts[mid..].join("-");
        c.text("F3", 13.0, MARGIN + 26.0, cursor + 49.0, &line1);
        c.text("F3", 13.0, MARGIN + 26.0, cursor + 66.0, &line2);
    } else {
        c.text("F3", 13.0, MARGIN + 26.0, cursor + 57.0, clean_code);
    }

    c.fill_rgb(0.24, 0.30, 0.40);
    let rec_desc = wrap_text(
        "Cette clé permet de déverrouiller votre coffre et réinitialiser votre mot de passe maître en cas d'oubli, ainsi que de restaurer vos sauvegardes .lvbk (mots de passe et codes 2FA inclus) après un vol ou une perte.",
        60,
    );
    for (idx, line) in rec_desc.iter().take(4).enumerate() {
        c.text("F1", 8.8, MARGIN + 16.0, cursor + 93.0 + idx as f32 * 13.0, line);
    }

    c.draw_qr(clean_code, qr_x, qr_top, qr_size)?;

    cursor += card2_h + 14.0;

    // Card 3: Mot de passe maître (handwritten blank line)
    let card3_h = 84.0;
    c.fill_rgb(1.0, 1.0, 1.0);
    c.stroke_rgb(0.84, 0.88, 0.92);
    c.line_width(0.9);
    c.rounded_rect(MARGIN, cursor, CONTENT_W, card3_h, 10.0, "B");

    c.fill_rgb(0.07, 0.09, 0.15);
    c.text(
        "F2",
        9.5,
        MARGIN + 16.0,
        cursor + 20.0,
        "MOT DE PASSE MAÎTRE (FACULTATIF · À ÉCRIRE À LA MAIN APRÈS IMPRESSION)",
    );
    c.stroke_rgb(0.55, 0.60, 0.68);
    c.line_width(0.9);
    c.dashed_line(MARGIN + 16.0, cursor + 52.0, MARGIN + CONTENT_W - 16.0);
    c.fill_rgb(0.42, 0.47, 0.55);
    c.text(
        "F1",
        8.5,
        MARGIN + 16.0,
        cursor + 70.0,
        "LocalVault n'inscrit jamais votre mot de passe maître dans ce PDF. Ne le notez à la main que si ce document est rangé en lieu sûr.",
    );

    cursor += card3_h + 14.0;

    // Card 4: Sauvegardes chiffrées (.lvbk) & Proches gardiens
    let guardian_lines = data.guardians.len().clamp(1, 3);
    let card4_h = 84.0 + guardian_lines as f32 * 14.0;
    c.fill_rgb(0.976, 0.984, 0.992);
    c.stroke_rgb(0.84, 0.88, 0.92);
    c.line_width(0.9);
    c.rounded_rect(MARGIN, cursor, CONTENT_W, card4_h, 10.0, "B");

    c.fill_rgb(0.07, 0.09, 0.15);
    c.text(
        "F2",
        9.5,
        MARGIN + 16.0,
        cursor + 20.0,
        "OÙ RETROUVER VOS SAUVEGARDES CHIFFRÉES (.lvbk)",
    );

    let folder_text = if data.sync_folder_path.trim().is_empty() {
        "Non configuré (activez un dossier iCloud Drive, Google Drive, Dropbox ou clé USB dans Réglages > Sauvegarde)".to_string()
    } else {
        truncate_middle(data.sync_folder_path.trim(), 76)
    };
    c.fill_rgb(0.42, 0.47, 0.55);
    c.text("F2", 8.5, MARGIN + 16.0, cursor + 38.0, "Dossier synchronisé personnel :");
    c.fill_rgb(0.07, 0.09, 0.15);
    let folder_wrapped = wrap_text(&folder_text, 84);
    for (idx, line) in folder_wrapped.iter().take(2).enumerate() {
        c.text("F1", 8.8, MARGIN + 16.0, cursor + 51.0 + idx as f32 * 12.0, line);
    }

    let g_base = cursor + 76.0;
    c.fill_rgb(0.42, 0.47, 0.55);
    c.text("F2", 8.5, MARGIN + 16.0, g_base, "Proches gardiens P2P :");
    c.fill_rgb(0.07, 0.09, 0.15);
    if data.guardians.is_empty() {
        c.text(
            "F1",
            8.8,
            MARGIN + 124.0,
            g_base,
            "Aucun proche gardien configuré pour le moment.",
        );
    } else {
        for (idx, (label, device)) in data.guardians.iter().take(3).enumerate() {
            let line = format!("• {} ({})", label.trim(), device.trim());
            c.text(
                "F1",
                8.8,
                MARGIN + 22.0,
                g_base + 14.0 + idx as f32 * 13.0,
                &truncate_middle(&line, 80),
            );
        }
    }

    cursor += card4_h + 14.0;

    // Card 5: En cas de vol ou de perte totale (Mac + iPhone)
    let card5_h = 136.0;
    c.fill_rgb(1.0, 0.965, 0.965);
    c.stroke_rgb(0.95, 0.72, 0.72);
    c.line_width(1.0);
    c.rounded_rect(MARGIN, cursor, CONTENT_W, card5_h, 10.0, "B");

    c.fill_rgb(0.65, 0.11, 0.11);
    c.text(
        "F2",
        9.5,
        MARGIN + 16.0,
        cursor + 20.0,
        "EN CAS DE VOL OU DE PERTE TOTALE (MAC + IPHONE)",
    );

    let steps = [
        "1. Installez LocalVault sur votre nouvel appareil (Mac ou iPhone).",
        "2. Sur l'écran d'accueil, cliquez sur « Restaurer une sauvegarde ».",
        "3. Choisissez votre dernier fichier .lvbk (iCloud Drive, Google Drive, Dropbox, clé USB) ou scannez le QR d'un proche gardien.",
        "4. Choisissez « Code de récupération », saisissez ou scannez la clé 160 bits ci-dessus, puis définissez un nouveau mot de passe maître.",
    ];
    c.fill_rgb(0.32, 0.10, 0.10);
    let mut step_y = cursor + 38.0;
    for step in steps {
        for line in wrap_text(step, 86) {
            c.text("F1", 8.8, MARGIN + 16.0, step_y, &line);
            step_y += 12.5;
        }
        step_y += 2.5;
    }

    // Security footer
    let footer_top = PAGE_H - 46.0;
    c.stroke_rgb(0.88, 0.91, 0.94);
    c.line_width(0.8);
    c.solid_line(MARGIN, footer_top, PAGE_W - MARGIN);
    c.fill_rgb(0.55, 0.18, 0.18);
    c.text(
        "F2",
        8.2,
        MARGIN,
        footer_top + 14.0,
        "Conseil de sécurité : imprimez ce PDF ou rangez-le hors de cet ordinateur (coffre, clé USB). Supprimez-le du dossier Téléchargements.",
    );
    c.fill_rgb(0.45, 0.50, 0.58);
    c.text(
        "F1",
        8.0,
        MARGIN,
        footer_top + 27.0,
        "LocalVault · Conçu par Soflution · Zéro cloud, zéro serveur, vos secrets vous appartiennent.",
    );

    // Assemble PDF 1.4 object table
    let mut pdf = Vec::with_capacity(c.ops.len() + 2048);
    pdf.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");

    let mut offsets: Vec<usize> = Vec::with_capacity(7);
    let mut push_obj = |body: &[u8]| {
        offsets.push(pdf.len());
        let id = offsets.len();
        let header = format!("{id} 0 obj\n");
        pdf.extend_from_slice(header.as_bytes());
        pdf.extend_from_slice(body);
        pdf.extend_from_slice(b"\nendobj\n");
    };

    // 1: Catalog
    push_obj(b"<< /Type /Catalog /Pages 2 0 R >>");
    // 2: Pages
    push_obj(b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    // 3: Page (A4)
    let page_obj = format!(
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {PAGE_W:.2} {PAGE_H:.2}] \
         /Resources << /Font << /F1 4 0 R /F2 5 0 R /F3 6 0 R >> >> \
         /Contents 7 0 R >>"
    );
    push_obj(page_obj.as_bytes());
    // 4, 5, 6: Standard Type 1 fonts with WinAnsiEncoding for French accents
    push_obj(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>");
    push_obj(
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold /Encoding /WinAnsiEncoding >>",
    );
    push_obj(
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Courier-Bold /Encoding /WinAnsiEncoding >>",
    );
    // 7: Content stream
    let mut stream_obj = Vec::with_capacity(c.ops.len() + 64);
    let stream_head = format!("<< /Length {} >>\nstream\n", c.ops.len());
    stream_obj.extend_from_slice(stream_head.as_bytes());
    stream_obj.extend_from_slice(&c.ops);
    stream_obj.extend_from_slice(b"endstream");
    push_obj(&stream_obj);

    // Xref & trailer
    let xref_offset = pdf.len();
    let xref_head = format!("xref\n0 {}\n", offsets.len() + 1);
    pdf.extend_from_slice(xref_head.as_bytes());
    pdf.extend_from_slice(b"0000000000 65535 f \n");
    for off in &offsets {
        let row = format!("{off:010} 00000 n \n");
        pdf.extend_from_slice(row.as_bytes());
    }
    let trailer = format!(
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n",
        offsets.len() + 1
    );
    pdf.extend_from_slice(trailer.as_bytes());

    Ok(pdf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_valid_a4_pdf_with_french_text_and_vector_qr() {
        let guardians = vec![("Alice".to_string(), "MacBook Air".to_string())];
        let bytes = build_emergency_kit_pdf(&EmergencyKitData {
            profile_name: "Camille Martin",
            profile_email: "camille@exemple.fr",
            recovery_code: "LV-ABCD-EFGH-JKLM-NPQR-STUV-WXYZ-2345-6789",
            created_date_fr: "10/12/2026",
            vault_path: "/Users/camille/Library/Application Support/LocalVault/vault.db",
            sync_folder_path: "/Users/camille/Library/Mobile Documents/com~apple~CloudDocs/LocalVault",
            guardians: &guardians,
        })
        .expect("pdf generated");

        assert!(bytes.starts_with(b"%PDF-1.4\n"));
        assert!(bytes.ends_with(b"%%EOF\n"));
        assert!(bytes.len() > 2500);
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.contains("/MediaBox [0 0 595.28 841.89]"));
        assert!(text.contains("LV-ABCD-EFGH-JKLM-"));
        assert!(text.contains("camille@exemple.fr"));
        assert!(text.contains("re f"));
    }
}
