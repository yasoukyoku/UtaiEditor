## The project that UtaiEditor opens by itself, and what became of its file (ADR-0007 items 10c to 10f).

document-opening = UtaiEditor is still opening your project.
    .action = This can take longer if the drive is slow. If this message stays, restart UtaiEditor.

# These three stand in the place of the error that names the file.
document-gone = { $path } was there a moment ago and is gone now. Security software may have moved it away.
    .action = Look for the file in your security software and put it back. If you do not need the work in it, start a new project.
document-newer = { $path } was written by a newer version of UtaiEditor (file format { $format }), so this version cannot open it.
    .action = Use the newer version of UtaiEditor, or start a new project here. If you start a new one, UtaiEditor keeps this file under another name.
document-running = Your project is open in another UtaiEditor that is still running (it uses { $path }).
    .action = Go on working there, or close it. Your project then opens here.

# These two follow the error that names the file and says why it cannot be used.
document-held = UtaiEditor tries again by itself every few seconds.
document-closed = Your project is not open. UtaiEditor has not changed or deleted your earlier work.
    .action = Try again once the problem is solved, or start a new project. If you start a new one, UtaiEditor keeps the file with your earlier work under another name.

# Follows the error that UtaiEditor did not open the project again, if there are changes that it can leave out.
document-without-last = You can also open your project without its last changes. Depending on where UtaiEditor stopped, that can leave out a single change or almost all of your work. UtaiEditor keeps the file with all of your work under another name.

# The reason follows it.
document-not-begun = UtaiEditor could not do what you chose.
document-no-before = UtaiEditor could not open your project without its last changes, because it does not know which changes in { $path } it would have to leave out.

document-damaged = A part of { $path } was damaged, so UtaiEditor could not restore your last changes completely. It opened your project as it was before the damaged part and kept the file as { $kept_as }.
    .action = Check your project and make the missing changes again. The details are in the log files.

document-damaged-held = A part of { $path } is damaged, so UtaiEditor could not restore your last changes completely. It opened your project as it was before the damaged part. You can look at the project but not change it now, because UtaiEditor cannot keep the damaged file under another name yet.
    .action = Close programs that may be using the file, and check its permissions and the free space on the drive. Then make your next change. If that does not help, move the file to another folder yourself, but do not delete it.

document-altered = { $path } was no longer as UtaiEditor had saved it. Nothing is missing from your project: UtaiEditor saved all of it again and kept the other file as { $kept_as }.
    .action = You do not need to do anything.

document-replaced = { $path } had been replaced by another copy of your project, and UtaiEditor goes on with that copy. The project as you had it open before is kept as { $kept_as }.
    .action = Check the project that is open now. If you need the one from before, close UtaiEditor, move { $path } to another folder and give the kept file the name of the one that you moved.

document-before = UtaiEditor opened your project without its last changes, because a part of UtaiEditor had stopped each time that it opened the whole project. The file with all of your work is kept as { $kept_as }.
    .action = Check your project and make the missing changes again. Do not delete the kept file: a later version of UtaiEditor may be able to open it. To try it once more, close UtaiEditor, move { $path } to another folder and give the kept file the name of the one that you moved.

document-new = UtaiEditor started a new project. The file with your earlier work is still there: { $kept_as }
    .action = If you still need that work, do not delete this file. To go back to it once the problem is solved, close UtaiEditor, move { $path } to another folder and give the kept file the name of the one that you moved.
