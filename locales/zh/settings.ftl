## Settings and what became of their file (ADR-0014 items 10 and 11, ADR-0016 items 15 and 17).

settings-language = 语言

# The name of this language in itself. Every list of languages shows it like this, whatever language it is in.
settings-language-name = 简体中文
settings-language-system = 跟随系统

settings-defaults = 当前使用默认设置。

settings-too-large = 设置文件 { $path } 的大小上限为 256 KB。该文件已超过上限，或者加入这次更改后会超过上限，因此 UtaiEditor 没有改动它。
    .action = 请从文件中删除不需要的条目，或者重命名该文件，以默认设置重新开始。

settings-set-aside = 设置文件 { $path } 已损坏，无法使用。UtaiEditor 已将它保留为 { $kept_as }。
    .action = 如需继续使用该文件，请先关闭 UtaiEditor，修正保留的文件，再改回原来的文件名。详细信息在日志文件中。
