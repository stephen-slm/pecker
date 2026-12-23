# Inter and JetBrains Mono

JetBrains Mono regular and semibold are copied unchanged from the
[JetBrains Mono project](https://github.com/JetBrains/JetBrainsMono/tree/master/fonts/ttf).
Code explicitly enables the `calt` and `liga` OpenType features. The NL variant
omits ligature substitutions, so Pecker uses the standard family for ligatures.
See [OFL-JetBrainsMono.txt](OFL-JetBrainsMono.txt) for its license.

The three Inter 4.001 faces are copied unchanged from GitButler's native
client: regular (400), medium (440, registered as 500), and semibold (540,
registered as 600). They provide the UI typography, including the keyboard
symbols added by GitButler. See [OFL-Inter.txt](OFL-Inter.txt) for their license.

All faces are embedded in Pecker and registered with GPUI, independently of
which fonts are installed on the machine.
