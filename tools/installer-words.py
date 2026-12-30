#!/usr/bin/env python3
"""Writes installer/languages.nsh from installer/words.json: the setup in every language that NSIS has too."""
import json, pathlib
here = pathlib.Path(__file__).resolve().parent.parent / "installer"
NSIS = {
    "en": "English", "ar": "Arabic", "zh-Hans": "SimpChinese", "zh-Hant": "TradChinese", "ru": "Russian", "es": "Spanish", "pt-BR": "PortugueseBR", "pt-PT": "Portuguese", "de": "German", "fr": "French",
    "it": "Italian", "pl": "Polish", "uk": "Ukrainian", "be": "Belarusian", "nl": "Dutch", "af": "Afrikaans", "sv": "Swedish", "da": "Danish", "nb": "Norwegian", "is": "Icelandic", "fi": "Finnish", "et": "Estonian",
    "cs": "Czech", "sk": "Slovak", "sl": "Slovenian", "hr": "Croatian", "sr": "SerbianLatin", "mk": "Macedonian", "bg": "Bulgarian", "hu": "Hungarian", "ro": "Romanian", "el": "Greek", "sq": "Albanian",
    "lt": "Lithuanian", "lv": "Latvian", "ca": "Catalan", "gl": "Galician", "eu": "Basque", "ga": "Irish", "tr": "Turkish", "uz": "Uzbek", "mn": "Mongolian", "ka": "Georgian", "hy": "Armenian",
    "ja": "Japanese", "ko": "Korean", "th": "Thai", "vi": "Vietnamese", "id": "Indonesian", "ms": "Malay", "hi": "Hindi",
}
words = json.loads((here / "words.json").read_text("utf8"))
out = ["; Made by tools/installer-words.py from words.json."]
order = ["en"] + sorted((c for c in words if c in NSIS and c != "en"), key=lambda c: NSIS[c])
for c in order:
    # The Arabic one's own words are better than NSIS's.
    out.append('!insertmacro MUI_LANGUAGEEX "lang" "Arabic"' if c == "ar" else f'!insertmacro MUI_LANGUAGE "{NSIS[c]}"')
for name in ("SecMain", "SecDesk", "SecAuto", "Need64"):
    for c in order:
        text = words[c][name].replace("$", "$$").replace('"', '$\\"')
        out.append(f'LangString {name} ${{LANG_{NSIS[c].upper()}}} "{text}"')
(here / "languages.nsh").write_text("\n".join(out) + "\n", "utf8")
print(len(order), "languages in the setup")
