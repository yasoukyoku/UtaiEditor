## Settings and what became of their file (ADR-0014 items 10 and 11, ADR-0016 items 15 and 17).

settings-language = Language

# The name of this language in itself. Every list of languages shows it like this, whatever language it is in.
settings-language-name = English
settings-language-system = Same as Windows

settings-defaults = Default settings are in use.

settings-too-large = The settings file { $path } may have at most 256 KB. It is larger, or would be with this change, so UtaiEditor left it as it is.
    .action = Remove entries that you do not need from the file, or rename it to start again with default settings.

settings-set-aside = The settings file { $path } was damaged and could not be used. UtaiEditor kept it as { $kept_as }.
    .action = To use it again, close UtaiEditor, correct the kept file and give it its old name. The details are in the log files.
