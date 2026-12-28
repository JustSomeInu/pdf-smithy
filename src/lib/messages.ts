// Errors and warnings of the backend in the user's language. The backend speaks English; its
// texts are recognized here. `{problem}` holds another message, `{fields}` a list of names.
import { language, msg, t } from "./i18n";

const MESSAGES = [
  msg("Unknown document {id}"),
  msg("Word, Excel and PowerPoint files need an office program on this computer"),
  msg("This file could not be turned into a PDF. It may be damaged or protected with a password"),
  msg("macOS does not let PDF Smithy use Pages, Numbers or Keynote. Allow it in System Settings › Privacy & Security › Automation"),
  msg("This PDF is password protected"),
  msg("This PDF is password protected. Open it under Advanced › Password protection"),
  msg("Not a readable PDF: {problem}"),
  msg("Not a readable picture: {problem}"),
  msg("Not a readable picture"),
  msg("This picture cannot be read: {problem}"),
  msg("This picture is larger than 50 MB"),
  msg("This picture is too large (over 200 megapixels)"),
  msg("PDF error: {problem}"),
  msg("I/O error: {problem}"),
  msg("Nothing has been exported yet"),
  msg("A file is no longer open"),
  msg("There are no pages to export"),
  msg("Choose an output path first"),
  msg("Choose a folder for the pictures"),
  msg("Choose a folder for the files"),
  msg("This file could not be processed"),
  msg("Refusing to overwrite the source file {path}"),
  msg("{path} already exists"),
  msg("That app was not found. Open it once, then try again."),
  msg("These are too many pictures to send at once"),
  msg("{path} is no longer there."),
  msg("{path} is no longer there"),
  msg("The folder could not be opened"),
  msg("The app's data folder was not found"),
  msg("This is not a project of PDF Smithy"),
  msg("This project was saved by a newer version of PDF Smithy"),
  msg("The computer refused to sleep. {problem}"),
  msg("A file could not be made smaller than {size}, so it is over your limit of {limit}. Splitting it or leaving out pages helps"),
  msg("Pictures were reduced to {dpi} DPI (quality {quality}) to stay under {limit}"),
  msg("Page {n} is too large for {dpi} DPI. Choose a lower resolution"),
  msg("The text placed on page {n} has characters that cannot be printed: {bad}"),
  msg("The stamp has characters that cannot be printed: {bad}"),
  msg("The field “{field}” in {file} has characters that cannot be printed: {bad}"),
  msg("The text in field “{field}” is longer than the field and is cut off"),
  msg("Form fields were removed together with the values you filled in. Choose “Make fixed” for the form to keep them"),
  msg("Page {n}: pixelate/blur needs pdfium to render the page ({problem}); black boxes used instead"),
  msg("Auto-OCR skipped: pdfium is not available to render pages"),
  msg("Auto-OCR skipped: {problem}"),
  msg("OCR failed on page {n}: {problem}"),
  msg("OCR models are not downloaded yet"),
  msg("downloaded {name} does not match its pinned checksum (got {hash})"),
  msg("The document metadata still contains redacted text ({fields}). Turn on “Remove document details” or change it there"),
  msg("{problem}. The bookmark titles cannot be checked against it"),
  msg("The redaction on output page {pages} covers something that is not readable text, such as a scan"),
  msg("The text under the redactions could not be read ({problem})"),
  msg("The bookmarks were left out, because their titles could not be checked against the redactions"),
  msg("1 bookmark title repeats redacted text and was exported as “Redacted”"),
  msg("{n} bookmark titles repeat redacted text and were exported as “Redacted”"),
  msg("Redaction check skipped: pdfium is not available to read the result back"),
  msg("Redaction check failed: {problem}"),
  msg("Some text under a redaction box could not be removed (output page {pages}). Nothing was written. Enlarge the box and export again."),
];

const escape = (text: string) => text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
const PATTERNS = MESSAGES.map((text) => ({ text, pattern: new RegExp(`^${text.split(/\{(\w+)\}/).map((part, i) => (i % 2 ? `(?<${part}>.*?)` : escape(part))).join("")}$`, "s") }));

/** Translates a backend message. What it does not know, such as the words of the system, stays. */
export function tm(message: string): string {
  if (language() === "en") return message;
  for (const { text, pattern } of PATTERNS) {
    const found = pattern.exec(message);
    if (!found) continue;
    const params = Object.fromEntries(
      Object.entries(found.groups ?? {}).map(([name, value]) => {
        if (name === "problem") return [name, tm(value)];
        if (name === "fields") return [name, value.split(", ").map((v) => t(v)).join(", ")];
        return [name, name === "size" || name === "limit" ? value.replace(".", ",") : value];
      }),
    );
    return t(text, params);
  }
  return message;
}
