## The project that UtaiEditor opens by itself, and what became of its file (ADR-0007 items 10c to 10f).

document-opening = プロジェクトを開いています。もうしばらくお待ちください。
    .action = ドライブが遅い場合は、時間がかかることがあります。このメッセージが消えない場合は、UtaiEditor を再起動してください。

# These three stand in the place of the error that names the file.
document-gone = 先ほどまであった { $path } が見つかりません。セキュリティソフトがファイルを移動した可能性があります。
    .action = セキュリティソフトでこのファイルを探し、元の場所に戻してください。ファイルに入っている作業が必要ない場合は、新しいプロジェクトを作成してください。
document-newer = { $path } は、より新しいバージョンの UtaiEditor で書き込まれているため（ファイル形式 { $format }）、このバージョンでは開けません。
    .action = 新しいバージョンの UtaiEditor を使用するか、ここで新しいプロジェクトを作成してください。新しく作成する場合、このファイルは別の名前で残ります。
document-running = プロジェクトは、すでに起動している別の UtaiEditor で開かれています（{ $path } を使用中）。
    .action = そちらで作業を続けるか、そちらを終了してください。終了すると、プロジェクトがここで開きます。

# These two follow the error that names the file and says why it cannot be used.
document-held = UtaiEditor は数秒ごとに自動でもう一度開こうとします。
document-closed = プロジェクトは開かれていません。これまでの作業は変更も削除もされていません。
    .action = 問題が解決してからもう一度試すか、新しいプロジェクトを作成してください。新しく作成する場合、これまでの作業が入ったファイルは別の名前で残ります。

# Follows the error that UtaiEditor did not open the project again, if there are changes that it can leave out.
document-without-last = 直近の変更を除いてプロジェクトを開くこともできます。UtaiEditor が停止した位置によって、除かれるのが 1 つの変更だけのこともあれば、作業のほとんどになることもあります。すべての作業が入ったファイルは別の名前で残ります。

# The reason follows it.
document-not-begun = 選択した操作を実行できませんでした。
document-no-before = 直近の変更を除いてプロジェクトを開くことはできませんでした。{ $path } のどの変更を除けばよいか、UtaiEditor には判断できません。

document-damaged = { $path } の一部が破損していたため、直近の変更を完全には復元できませんでした。UtaiEditor は破損した部分より前の状態でプロジェクトを開き、このファイルを { $kept_as } として残しました。
    .action = プロジェクトを確認し、足りない変更をもう一度行ってください。詳しい情報はログファイルにあります。

document-damaged-held = { $path } の一部が破損しているため、直近の変更を完全には復元できませんでした。UtaiEditor は破損した部分より前の状態でプロジェクトを開きました。破損したファイルをまだ別の名前で残せないため、今はプロジェクトを見ることはできますが、変更することはできません。
    .action = ファイルを使用している可能性のあるプログラムを閉じ、アクセス権とディスクの空き容量を確認してから、次の変更を行ってください。それでもうまくいかない場合は、このファイルを自分で別のフォルダーに移してください。ファイルは削除しないでください。

document-altered = { $path } は、UtaiEditor が保存したときの内容と違っていました。プロジェクトから失われたものはありません。UtaiEditor はプロジェクト全体を保存し直し、違っていたファイルを { $kept_as } として残しました。
    .action = 何もする必要はありません。

document-replaced = { $path } がプロジェクトの別のコピーに置き換わっていたため、UtaiEditor はそのコピーで作業を続けます。それまで開いていたプロジェクトは { $kept_as } として残しました。
    .action = 今開いているプロジェクトを確認してください。それまでのプロジェクトが必要な場合は、UtaiEditor を終了し、{ $path } を別のフォルダーに移してから、残っているファイルを、移したファイルと同じ名前に変更してください。

document-before = プロジェクト全体を開くたびに UtaiEditor の一部が停止したため、直近の変更を除いてプロジェクトを開きました。すべての作業が入ったファイルは { $kept_as } として残しました。
    .action = プロジェクトを確認し、足りない変更をもう一度行ってください。残っているファイルは、今後のバージョンの UtaiEditor で開ける可能性があるため、削除しないでください。もう一度開いてみるには、UtaiEditor を終了し、{ $path } を別のフォルダーに移してから、残っているファイルを、移したファイルと同じ名前に変更してください。

document-new = 新しいプロジェクトを作成しました。これまでの作業が入ったファイルは残っています：{ $kept_as }
    .action = その作業がまだ必要な場合は、このファイルを削除しないでください。問題が解決した後にその作業へ戻るには、UtaiEditor を終了し、{ $path } を別のフォルダーに移してから、残っているファイルを、移したファイルと同じ名前に変更してください。
