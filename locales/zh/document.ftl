## The project that UtaiEditor opens by itself, and what became of its file (ADR-0007 items 10c to 10f).

document-opening = 正在打开您的工程，请稍候。
    .action = 如果磁盘较慢，可能需要更长时间。如果这条消息一直不消失，请重新启动 UtaiEditor。

# These three stand in the place of the error that names the file.
document-gone = { $path } 刚才还在，现在找不到了。安全软件可能把它移走了。
    .action = 请在安全软件中找到该文件并恢复到原处。如果不需要其中的工作，可以新建工程。
document-newer = { $path } 是由较新版本的 UtaiEditor 写入的（文件格式 { $format }），当前版本无法打开。
    .action = 请使用较新版本的 UtaiEditor，或者在这里新建工程。如果新建工程，这个文件会以另一个名称保留下来。
document-running = 您的工程已在另一个正在运行的 UtaiEditor 中打开（{ $path } 正被它使用）。
    .action = 请在那边继续工作，或者把它关闭。关闭后，工程会在这里打开。

# These two follow the error that names the file and says why it cannot be used.
document-held = UtaiEditor 每隔几秒会自动再试一次。
document-closed = 您的工程没有打开。您之前的工作没有被更改或删除。
    .action = 请在问题解决后再试一次，或者新建工程。如果新建工程，之前工作的文件会以另一个名称保留下来。

# Follows the error that UtaiEditor did not open the project again, if there are changes that it can leave out.
document-without-last = 您也可以打开不含最后修改的工程。根据 UtaiEditor 停止时的位置，略去的可能只是一处修改，也可能几乎是您的全部工作。包含全部工作的文件会以另一个名称保留下来。

# The reason follows it.
document-not-begun = UtaiEditor 没能执行您选择的操作。
document-no-before = UtaiEditor 没能打开不含最后修改的工程，因为它无法确定应该略去 { $path } 中的哪些修改。

document-damaged = { $path } 有一部分已损坏，所以 UtaiEditor 没能完全恢复您最后的修改。工程已恢复到损坏部分之前的状态，该文件已保留为 { $kept_as }。
    .action = 请检查您的工程，把缺少的修改重新做一遍。详细信息在日志文件中。

document-damaged-held = { $path } 有一部分已损坏，所以 UtaiEditor 没能完全恢复您最后的修改。工程已恢复到损坏部分之前的状态。由于暂时无法用另一个名称保留损坏的文件，现在只能查看工程，不能修改。
    .action = 请关闭可能正在使用该文件的程序，检查访问权限和磁盘剩余空间，然后再继续修改。如果仍然不行，请自行把该文件移到其他文件夹，但不要删除它。

document-altered = { $path } 的内容与 UtaiEditor 保存时的不一样了。您的工程没有缺少任何内容：UtaiEditor 已重新保存整个工程，并把那个文件保留为 { $kept_as }。
    .action = 您不需要做任何事。

document-replaced = { $path } 已被工程的另一个副本替换，UtaiEditor 将继续使用那个副本。您之前打开的工程已保留为 { $kept_as }。
    .action = 请检查现在打开的工程。如果需要之前的工程，请关闭 UtaiEditor，把 { $path } 移到其他文件夹，再把保留下来的文件改成被移走的那个文件的名称。

document-before = 每次打开整个工程时，UtaiEditor 的某个组成部分都会停止运行，所以 UtaiEditor 打开了不含最后修改的工程。包含全部工作的文件已保留为 { $kept_as }。
    .action = 请检查您的工程，把缺少的修改重新做一遍。UtaiEditor 的后续版本也许能打开保留下来的文件，请不要删除它。如果想再试一次，请关闭 UtaiEditor，把 { $path } 移到其他文件夹，再把保留下来的文件改成被移走的那个文件的名称。

document-new = 已新建工程。保存着您之前工作的文件还在：{ $kept_as }
    .action = 如果还需要之前的工作，请不要删除这个文件。问题解决后如果想回到之前的工作，请关闭 UtaiEditor，把 { $path } 移到其他文件夹，再把保留下来的文件改成被移走的那个文件的名称。
