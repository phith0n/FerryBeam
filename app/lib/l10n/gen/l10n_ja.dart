// ignore: unused_import
import 'package:intl/intl.dart' as intl;

import 'l10n.dart';

// ignore_for_file: type=lint

/// The translations for Japanese (`ja`).
class L10nJa extends L10n {
  L10nJa([String locale = 'ja']) : super(locale);

  @override
  String get navDevices => 'デバイス';

  @override
  String get navSettings => '設定';

  @override
  String lastSeen(String ago) {
    return '最終オンライン：$ago';
  }

  @override
  String get today => '今日';

  @override
  String get yesterday => '昨日';

  @override
  String get agoJustNow => 'たった今';

  @override
  String agoMinutes(int n) {
    return '$n 分前';
  }

  @override
  String agoHours(int n) {
    return '$n 時間前';
  }

  @override
  String agoDays(int n) {
    return '$n 日前';
  }

  @override
  String remainingSeconds(int n) {
    return '残り $n 秒';
  }

  @override
  String remainingMinutes(int n) {
    return '残り $n 分';
  }

  @override
  String remainingHours(int n) {
    return '残り $n 時間';
  }

  @override
  String get thisDevice => 'このデバイス';

  @override
  String get removedDevice => '削除したデバイス';

  @override
  String otherDevices(int count) {
    String _temp0 = intl.Intl.pluralLogic(
      count,
      locale: localeName,
      other: 'ほかのデバイス（$count）',
      zero: 'ほかのデバイス',
    );
    return '$_temp0';
  }

  @override
  String get cancel => 'キャンセル';

  @override
  String get close => '閉じる';

  @override
  String get save => '保存';

  @override
  String get change => '変更';

  @override
  String get copy => 'コピー';

  @override
  String get select => '選択';

  @override
  String selectedCount(int count) {
    return '$count 件を選択中';
  }

  @override
  String get forward => '転送';

  @override
  String get copied => 'コピーしました';

  @override
  String get delete => '削除';

  @override
  String get startFailed => 'FerryBeam を起動できませんでした。';

  @override
  String uploadCount(int count) {
    return '$count 個のファイルを送信中';
  }

  @override
  String preparingSend(int done, int total, int percent) {
    return '送信の準備中：$total 個中 $done 個目 · $percent%';
  }

  @override
  String preparingSendOne(int percent) {
    return '送信の準備中 · $percent%';
  }

  @override
  String get preparingTitle => '送信の準備中';

  @override
  String get startFailedStorage =>
      'このデバイスに保存されているデータが破損しているか、このバージョンの FerryBeam では読み込めないため、開けません。';

  @override
  String get startFailedKeychain =>
      'このデバイスの識別情報を保護するキーを、この Mac のキーチェーンから取得できませんでした。この Mac にログインしてロックが解除されていることを確認してから、FerryBeam をもう一度開いてください。';

  @override
  String get startFailedIdentityKey =>
      'このデバイスの識別情報が、この Mac のキーチェーンに保存されているキーと一致しないため、FerryBeam を開けません。Mac のキーチェーンをリセットした後に起こることがあります。この Mac で、新しいデバイスとしてやり直すことができます。';

  @override
  String get startFailedKeychainPhone =>
      'このデバイスの識別情報を保護するキーを、この iPhone のキーチェーンから取得できませんでした。iPhone を再起動した直後の場合は、一度ロックを解除してから、FerryBeam をもう一度開いてください。';

  @override
  String get startFailedIdentityKeyPhone =>
      'このデバイスの識別情報が、この iPhone のキーチェーンに保存されているキーと一致しないため、FerryBeam を開けません。新しい iPhone に移行した後や、バックアップから復元した後に起こることがあります。この iPhone で、新しいデバイスとしてやり直すことができます。';

  @override
  String get resetData => 'FerryBeam のデータを消去';

  @override
  String get resetDataTitle => 'FerryBeam のデータを消去しますか？';

  @override
  String get resetDataBody =>
      'このデバイスの FerryBeam の履歴、設定、受信ファイルがすべて削除されます。この操作は取り消せません。ほかの場所に保存したファイルは残ります。消去後は再度ペアリングが必要です。';

  @override
  String get resetAsNewDevice => 'FerryBeam のデータを消去してやり直す';

  @override
  String get resetAsNewDevicePhone => 'FerryBeam のデータを消去してやり直す';

  @override
  String get resetAsNewDeviceTitle => '新しいデバイスとしてやり直しますか？';

  @override
  String get resetAsNewDeviceBody =>
      'このデバイスの FerryBeam の履歴、設定、受信ファイルがすべて削除されます。この操作は取り消せません。ほかの場所に保存したファイルは残ります。消去後は再度ペアリングが必要です。先に、ほかのデバイスの一覧からこのデバイスを削除しておくことをおすすめします。';

  @override
  String get resetAsNewDeviceConfirm => '消去してやり直す';

  @override
  String get resetDevice => 'FerryBeam をリセット';

  @override
  String get resetDeviceTitle => 'FerryBeam をリセットしますか？';

  @override
  String get resetDeviceBody =>
      'ほかのデバイスとのペアリングが解除され、このデバイスの FerryBeam の履歴、設定、受信ファイルがすべて削除されます。この操作は取り消せません。ほかの場所に保存したファイルは残ります。再び使うにはペアリングが必要です。';

  @override
  String get resetDeviceConfirm => 'リセット';

  @override
  String get clear => '消去';

  @override
  String get relayOfficial => 'FerryBeam リレー';

  @override
  String get relayIroh => 'iroh 公開リレー';

  @override
  String get relayIrohBody =>
      'FerryBeam が使用しているネットワークライブラリ iroh の開発元が無料で提供しているリレーです。速度に制限があり、常に利用できるとは限りません。お試し用に適しています。';

  @override
  String get relayCustom => '独自のリレー';

  @override
  String get relayCustomBody => '自分で運用しているリレーサーバーを使います。';

  @override
  String get relayCustomUse => 'このアドレスを使用';

  @override
  String get relayCustomTest => '接続をテスト';

  @override
  String get relayUrlEmpty => 'リレーサーバーのアドレスを入力してください。';

  @override
  String get relayUrlNotHttps =>
      'アドレスは https:// で始まる必要があります（例：https://relay.example.com）';

  @override
  String get relayUrlInvalid => '有効な Web アドレスではありません。';

  @override
  String get relayUrlHasQuery => '? または # 以降を削除してください。';

  @override
  String get relayTesting => 'テスト中…';

  @override
  String relayTestOk(int ms) {
    return '接続できました。応答時間は $ms ミリ秒です。';
  }

  @override
  String get relayTestNotFound => 'このドメイン名が見つかりません。';

  @override
  String get relayTestTimeout => '6 秒以内に応答がありませんでした。';

  @override
  String get relayTestCertificate => '証明書が無効なため、安全な接続を確立できません。';

  @override
  String relayTestStatus(int status) {
    return 'サーバーは応答しました（$status）が、リレーではないようです。';
  }

  @override
  String get relayTestUnreachable => 'このサーバーに接続できませんでした。';

  @override
  String get relaySwitchNote => '切り替えると、すべての接続が数秒間途切れます。接続は自動的に再開されます。';

  @override
  String get relaySwitchTitle => '今すぐリレーを切り替えますか？';

  @override
  String get relaySwitchBusy =>
      'ファイルを転送中です。切り替えると接続が数秒間途切れます。転送は一時停止し、途切れたところから再開されます。';

  @override
  String get relaySwitchConfirm => '切り替える';

  @override
  String get errInsufficientSpace =>
      'ディスクの空き容量が足りません。空き容量を増やしてから「再試行」を選択してください。転送は途切れたところから再開されます。';

  @override
  String get errTooLarge => '上限の 64 GiB を超えるファイルはダウンロードできません。';

  @override
  String get fileHashMismatch => '受信した内容が元のファイルと一致しなかったため、破棄しました。もう一度お試しください。';

  @override
  String get changeSetting => '設定を変更';

  @override
  String get connectionCustom => 'カスタム';

  @override
  String get advancedSettings => '詳細設定';

  @override
  String get advancedServer => '接続サーバー';

  @override
  String get advancedServerIntro =>
      '2 台のデバイスが同じネットワーク上にないとき、このサーバー（リレー）を通じて互いを見つけ、データをやり取りします。サーバーは暗号化されたデータを転送するだけで、内容を読み取ることはできません。';

  @override
  String get relayOfficialBody =>
      'FerryBeam が運営しています。速度に制限があります。暗号化されたデータを転送するだけです。';

  @override
  String get serverLanOnly => '使用しない（ローカルネットワークのみ）';

  @override
  String get serverLanOnlyBody =>
      'どのサーバーにも接続しません。同じ Wi-Fi やローカルネットワーク上のデバイス、または Bluetooth がオンになっている近くのデバイスとだけデータをやり取りできます。';

  @override
  String get diagTitle => '接続診断';

  @override
  String get diagEntryHint => 'リレー、各デバイスへの経路、ネットワークのログ。';

  @override
  String get diagStatus => '現在の状態';

  @override
  String get diagRelaySetting => 'リレーの設定';

  @override
  String get diagRelayUrl => 'リレーの URL';

  @override
  String get diagRelayConnection => 'リレーへの接続';

  @override
  String get diagConnected => '接続済み';

  @override
  String get diagNotConnected => '未接続';

  @override
  String get diagDevices => 'デバイス';

  @override
  String get diagNoDevices => 'ほかのデバイスはありません';

  @override
  String get diagPeerOffline => 'オフライン';

  @override
  String get diagPeerDirect => '直接接続';

  @override
  String get diagPeerRelay => 'リレー';

  @override
  String get diagPeerBluetooth => 'Bluetooth';

  @override
  String get diagLog => 'ログ（新しい順）';

  @override
  String get diagCopyLog => 'ログをコピー';

  @override
  String get diagLogEmpty => 'ログはありません。';

  @override
  String get routeDirect => '接続済み';

  @override
  String get routeRelay => '接続済み（低速）';

  @override
  String get routeBluetooth => '接続済み（低速）';

  @override
  String get routeOffline => '未接続';

  @override
  String get routeDirectDetail => 'デバイス同士が直接接続されています。';

  @override
  String get routeRelayDetail =>
      'サーバーを経由してつながっているため、速度は遅めです。同じ Wi-Fi に接続すると速くなります。';

  @override
  String get routeBluetoothDetail =>
      'Bluetooth でつながっているため、速度は遅めです。同じ Wi-Fi に接続すると速くなります。';

  @override
  String get routeOfflineDetail =>
      '接続できません。そのデバイスで FerryBeam が開いていてネットワークにつながっているか、Bluetooth がオンの状態で近くにあることを確認してください。';

  @override
  String get routeRelayDetailWeb =>
      'サーバーを経由してつながっています。Web ブラウザは常にこの方法でつながるため、アプリ同士よりもファイルの転送に時間がかかります。';

  @override
  String get routeOfflineDetailWeb =>
      '接続できません。Web ブラウザとつながるのは、そのブラウザで FerryBeam の Web ページが開いていて、ネットワークにつながっているときだけです。';

  @override
  String get useRelay => '今すぐ受信';

  @override
  String fileSlowQuestion(String eta) {
    return 'このファイルは大きく、接続が低速です（所要時間の目安：$eta）。より速い接続になると、転送が自動的に始まります。';
  }

  @override
  String get fileWaitingFaster => 'より速い接続を待っています。転送は自動的に続行されます。';

  @override
  String get fileWaitingFasterSetting =>
      '直接接続を待っています。現在の設定では、直接接続時のみファイルを転送します。';

  @override
  String get fileTooLargeForSlowLine =>
      'このファイルは現在の接続で送るには大きすぎます。両方のデバイスを同じ Wi-Fi に接続すると、転送が自動的に始まります。';

  @override
  String fileSlowEta(String eta) {
    return '接続が低速です（残り時間の目安：$eta）。同じ Wi-Fi に接続すると速くなります。';
  }

  @override
  String get fileSlowLong => '接続が低速なため、時間がかかる場合があります。同じ Wi-Fi に接続すると速くなります。';

  @override
  String fileSlowEtaWeb(String eta) {
    return 'Web 版との転送には時間がかかります（残り時間の目安：$eta）。';
  }

  @override
  String get fileSlowLongWeb => 'Web 版とのファイル転送には時間がかかります。';

  @override
  String fileSlowQuestionWeb(String eta) {
    return 'Web 版からの受信には時間がかかります（目安：$eta）。「今すぐ受信」を選択すると開始します。';
  }

  @override
  String get fileWaitingWeb => 'Web 版とは直接接続できません。受信するには「今すぐ受信」を選択してください。';

  @override
  String get fileTooLargeWeb =>
      'このファイルは大きすぎるため、Web 版との間では送受信できません。送信するには、そのデバイスで FerryBeam アプリを使ってください。';

  @override
  String get fileDirectOnlyWeb =>
      'このファイルは受信できません。現在の設定では直接接続でのみファイルを受け取りますが、Web ブラウザは直接接続できません。';

  @override
  String get etaUnderMinute => '1 分未満';

  @override
  String etaMinutes(int n) {
    return '約 $n 分';
  }

  @override
  String etaHours(int n) {
    return '約 $n 時間';
  }

  @override
  String get etaLong => '長時間';

  @override
  String get pairCopyTicket => 'ペアリングコードをコピー';

  @override
  String get pairHowTo => '両方で「デバイスを追加」を開き、QR コードをスキャンするか、コードを貼り付けます。';

  @override
  String get pairCodeHidden => 'ペアリングコード（一部非表示）';

  @override
  String get pairAdd => '追加';

  @override
  String get pairAdding => '追加中';

  @override
  String pairAdded(String device) {
    return '「$device」を追加しました';
  }

  @override
  String get pairTicketCopied => 'ペアリングコードをコピーしました';

  @override
  String get pairTicketFailed => 'ペアリングコードを作成できませんでした。もう一度お試しください。';

  @override
  String get pairOrPaste => 'もう一方のデバイスのペアリングコードを貼り付け';

  @override
  String get pairInvalidTicket =>
      'FerryBeam のペアリングコードではありません。もう一方のデバイスでもう一度コピーしてください。';

  @override
  String get pairJoinFailed =>
      '接続できませんでした。もう一方で「デバイスを追加」を開いたまま、両方を同じ Wi-Fi に接続するか、両方の Bluetooth をオンにして近づけてください。';

  @override
  String get pairJoinFailedBluetooth =>
      'ネットワークに接続できず、Bluetooth でも見つかりませんでした。もう一方で「デバイスを追加」を開いたまま、両方の Bluetooth をオンにして近づけてください。';

  @override
  String get pairRequestBody => '今、このデバイスのコードをもう一方のデバイスにご自身で貼り付けた場合のみ許可してください。';

  @override
  String get scanNoPermission =>
      'スキャンにはカメラへのアクセスが必要です。システムの設定で許可するか、代わりにペアリングコードを貼り付けてください。';

  @override
  String get scanUnavailable => 'カメラを使用できません。代わりにペアリングコードを貼り付けてください。';

  @override
  String get errDetails => '詳細';

  @override
  String get errGeneric => '問題が発生したため、操作を完了できませんでした。しばらくしてからもう一度お試しください。';

  @override
  String get errInvalidArgument =>
      '一部の内容が正しくないため、操作を完了できませんでした。内容を確認して、もう一度お試しください。';

  @override
  String get errTicketExpired => 'ペアリングコードの有効期限が切れています。もう一度スキャンまたはコピーしてください。';

  @override
  String get errTicketRefused =>
      'ペアリングコードが無効です。すでに使用されたか、使えなくなっている可能性があります。もう一度スキャンまたはコピーしてください。';

  @override
  String get errPairingRejected => 'もう一方のデバイスでペアリングが拒否されました。';

  @override
  String get errPairingTimeout =>
      '応答がありません。新しいコードでやり直し、もう一方で確認を求められたら「許可」を選択してください。';

  @override
  String get errPairingInterrupted =>
      '接続が切れました。もう一方のデバイスで「デバイスを追加」を開いたまま、もう一度お試しください。';

  @override
  String get errPairingInterruptedBluetooth =>
      'Bluetooth 接続が切れました。両方のデバイスを近づけて、もう一度お試しください。';

  @override
  String get errPairingBusy => 'デバイスを追加中です。数秒後にもう一度お試しください。';

  @override
  String get errNotMember => 'そのデバイスはもうデバイス一覧にありません。';

  @override
  String get errNotFound => 'この項目が見つかりません。削除された可能性があります。';

  @override
  String get errInvalidState => '現在この操作は実行できません。しばらくしてからもう一度お試しください。';

  @override
  String get errAlreadyRunning => 'FerryBeam はすでに起動しています。先にもう一方を閉じてください。';

  @override
  String get errTooLargeGeneric => 'サイズが大きすぎるため送信できません。';

  @override
  String get errSourceGone => '元のファイルが移動または削除されたため、送信できません。';

  @override
  String get errIdentity => 'このデバイスの識別情報を読み込めませんでした。';

  @override
  String get errKeychainUnavailable =>
      'このデバイスの識別情報を保護するキーを、キーチェーンから取得できませんでした。';

  @override
  String get errIdentityKeyMismatch => 'このデバイスの識別情報が、キーチェーンに保存されているキーと一致しません。';

  @override
  String get errStorage => 'このデバイスに保存されているデータを読み込めませんでした。';

  @override
  String get errIo => 'ファイルの読み書きができませんでした。空き容量が十分にあり、保存先に書き込めることを確認してください。';

  @override
  String get errNetwork => 'ネットワークエラーが発生しました。接続を確認して、もう一度お試しください。';

  @override
  String get errProtocol =>
      'もう一方のデバイスから届いたデータを、このデバイスで読み取れませんでした。2 台のデバイスで FerryBeam のバージョンが異なる可能性があります。両方を最新バージョンにアップデートしてください。';

  @override
  String get errCrypto => '受信した項目を検証できなかったため、無視しました。';

  @override
  String get errUnsupported => 'この機能はまだ利用できません。';

  @override
  String get errShutdown => 'FerryBeam を終了しています。';

  @override
  String get errNoSource =>
      '現在、このファイルを提供できるデバイスがありません。送信元のデバイスがオンラインになると、ダウンロードが再開されます。';

  @override
  String get errMailboxFull =>
      '長い間オフラインのデバイスがあるため、現在そのデバイス宛ての内容をこれ以上保管できません。オンラインに戻ると自動的に同期されます。操作は不要です。';

  @override
  String get errMailboxForbidden =>
      '現在、新しい内容を受け取れないデバイスがあります。このデバイスとつながると自動的に同期されます。そのデバイスを削除した場合は、このメッセージは無視してかまいません。';

  @override
  String get removedBanner =>
      'このデバイスは、ほかのデバイスとのペアリングが解除されています。このデバイスにある内容はそのまま残ります。引き続き使うには、もう一度追加してください。';

  @override
  String get gotIt => 'OK';

  @override
  String removing(String device) {
    return '「$device」を削除中…';
  }

  @override
  String removedDone(String device) {
    return '「$device」を削除しました';
  }

  @override
  String get pairNoNetwork =>
      'ネットワークに接続されておらず、Bluetooth も利用できません。ネットワークに接続するか、設定で FerryBeam に Bluetooth の使用を許可してください。';

  @override
  String get pairInviteNoNetwork =>
      'ネットワークに接続されておらず、Bluetooth も利用できないため、ほかのデバイスからこのデバイスに接続できません。ネットワークに接続するか、設定で FerryBeam に Bluetooth の使用を許可してください。';

  @override
  String get errRemoved =>
      'このデバイスは、ほかのデバイスとのペアリングが解除されています。引き続き使うには、もう一度追加してください。';

  @override
  String get errRemoveFailed => 'デバイスを削除できませんでした。しばらくしてからもう一度お試しください。';

  @override
  String get retry => '再試行';

  @override
  String get view => '表示';

  @override
  String get moreActions => 'その他';

  @override
  String get attachFiles => 'ファイルを追加';

  @override
  String get pickPhotos => '写真';

  @override
  String get pickFiles => 'ファイル';

  @override
  String get photosAsOriginals => '写真をオリジナルのまま送信';

  @override
  String get photosAsOriginalsHint => '形式の変換や縮小をしません';

  @override
  String originalSize(String size) {
    return 'オリジナル $size';
  }

  @override
  String get send => '送信';

  @override
  String get removeAttachment => '添付を解除';

  @override
  String get sentText => '送信済み';

  @override
  String sentFiles(int count) {
    return '$count 個のファイルを送信しました';
  }

  @override
  String sentMessages(int count) {
    return '$count 件のメッセージを送信しました';
  }

  @override
  String get dropToSend => 'ドロップして送信';

  @override
  String get dropToAdd => 'ドロップしてファイルを追加';

  @override
  String get loadingOlder => '以前のメッセージを読み込み中';

  @override
  String get addDevice => 'デバイスを追加';

  @override
  String get emptyAloneTitle => '2 台目のデバイスを追加';

  @override
  String get emptyAloneBody =>
      'もう 1 台追加すると、スマートフォンやパソコンの間でテキストや写真、ファイルを送受信できます。';

  @override
  String get download => 'ダウンロード';

  @override
  String get resume => '再開';

  @override
  String filePartial(String progress) {
    return '$progress をダウンロード済み';
  }

  @override
  String fileWaitingFor(String device) {
    return '「$device」がオンラインになるのを待っています';
  }

  @override
  String fileSaved(String size) {
    return '$size、受信済み';
  }

  @override
  String fileSentFromHere(String size) {
    return '$size、このデバイスから送信';
  }

  @override
  String fileSourceGone(String device) {
    return '元のファイルは「$device」で移動または削除されました';
  }

  @override
  String get fileFailed => 'ダウンロードが中断されました';

  @override
  String get devicesEmpty => 'ほかのデバイスはまだありません。';

  @override
  String get devicesFootnote => 'メッセージは選択したデバイスにのみ送信されます。';

  @override
  String get deviceId => 'デバイス ID';

  @override
  String get rename => '名前を変更';

  @override
  String get renameTitle => 'このデバイスの名前を変更';

  @override
  String get renameHint => '例：書斎のパソコン';

  @override
  String get remove => '削除';

  @override
  String removeTitle(String device) {
    return '「$device」を削除しますか？';
  }

  @override
  String get removeBody =>
      'そのデバイスは新しい内容を受け取らなくなり、ほかのデバイスとも同期しなくなります。そのデバイスにすでに保存されている内容は削除されません。まれに、後でこのデバイスをもう一度ペアリングする必要がある場合があります。';

  @override
  String get pairScan => 'コードをスキャン';

  @override
  String pairRequestTitle(String device) {
    return '「$device」を追加しますか？';
  }

  @override
  String get pairAccept => '許可';

  @override
  String get pairReject => '拒否';

  @override
  String get scanHint => 'もう一方のデバイスに表示されているコードにカメラを向けてください';

  @override
  String get settingsAutoDownload => '自動ダウンロード';

  @override
  String get settingsAutoDownloadHint => 'これより大きいファイルは手動でダウンロードします。';

  @override
  String get settingsAutoDownloadHintAll => 'すべてのファイルを自動でダウンロードします。';

  @override
  String get settingsAutoDownloadHintNever => 'ファイルは手動でダウンロードします。';

  @override
  String get autoDownloadNever => 'しない';

  @override
  String get autoDownloadAlways => 'すべて';

  @override
  String autoDownloadUpTo(String size) {
    return '$size まで';
  }

  @override
  String get settingsServerUrl => 'メールボックスとプッシュ通知のサーバー';

  @override
  String get settingsServerUrlHint =>
      '自分で運用している ferrybeam-server のアドレス。空欄にすると標準のサーバーを使います。';

  @override
  String get settingsDefault => '標準';

  @override
  String get settingsUseDefault => '標準に戻す';

  @override
  String get settingsUrlInvalid => 'https:// で始まるアドレスを入力してください';

  @override
  String get settingsAutostart => 'Windows と同時に起動';

  @override
  String get settingsAutostartHint => 'タスクトレイで起動し、ウィンドウを開かずに受信できます。';

  @override
  String get settingsAboutSection => 'FerryBeam について';

  @override
  String settingsVersion(String version) {
    return 'バージョン $version';
  }

  @override
  String get settingsLicenses => 'オープンソースライセンス';

  @override
  String get trayShow => 'FerryBeam を開く';

  @override
  String get trayQuit => '終了';

  @override
  String notifyItems(int count) {
    return '新着メッセージ $count 件';
  }

  @override
  String get notifySaved => 'ファイルを保存しました';

  @override
  String transferCount(int count) {
    return '$count 個のファイル';
  }

  @override
  String get transferWaiting => '接続を待っています';

  @override
  String get fileSaveAs => '名前を付けて保存…';

  @override
  String get fileSave => '保存';

  @override
  String get fileOpenWith => 'ほかのアプリで開く';

  @override
  String get fileOpenFailed => 'ファイルを開けませんでした。';

  @override
  String get fileNoAppTitle => 'このデバイスではこのファイルを開けません';

  @override
  String get fileNoAppBody => '対応するアプリが見つかりませんでした。「ほかのアプリで開く」からアプリを選択してください。';

  @override
  String get fileProgramTitle => 'このファイルはプログラムの可能性があります';

  @override
  String get fileProgramBody =>
      '開くとパソコン上でプログラムが実行されるため、FerryBeam では開きません。安全だと確信できる場合は、フォルダで見つけてご自身で開いてください。Windows から再度確認を求められることがあります。';

  @override
  String get fileProgramBodyLinux =>
      '開くとパソコン上でプログラムが実行されるため、FerryBeam では開きません。安全だと確信できる場合は、フォルダで見つけてご自身で開いてください。';

  @override
  String get fileSavedDone => '保存しました';

  @override
  String get fileSavedToPhotos => '「写真」に保存しました';

  @override
  String get fileSaveFailed => 'ファイルを保存できませんでした。';

  @override
  String exportFreeSpace(String size) {
    return '保存しました。FerryBeam 内のコピーを削除して、$size の空き容量を確保しますか？';
  }

  @override
  String get keepInFerryBeam => '残す';

  @override
  String get deleteFromFerryBeam => 'FerryBeam から削除';

  @override
  String get fileRemovedLocal => 'FerryBeam から削除しました';

  @override
  String get fileRemoveFailed => 'ファイルを削除できませんでした。しばらくしてからもう一度お試しください。';

  @override
  String imageCounter(int index, int count) {
    return '$index / $count';
  }

  @override
  String get imagePrevious => '前へ';

  @override
  String get imageNext => '次へ';

  @override
  String get imageUnreadable => 'この画像はプレビューできません。';

  @override
  String get imageOpenInSystem => 'システムのビューアで開く';

  @override
  String get share => '共有';

  @override
  String get saveToPhotos => '「写真」に保存';

  @override
  String get imageCopy => '画像をコピー';

  @override
  String get imageCopied => '画像をコピーしました';

  @override
  String get imageCopyFailed => 'この画像をコピーできませんでした。';

  @override
  String get settingsStorageSection => 'ストレージ';

  @override
  String storageUsed(String size) {
    return 'FerryBeam の使用量：$size';
  }

  @override
  String get storageUnknown => 'FerryBeam の使用量を取得できません。';

  @override
  String storageFileCount(int count) {
    String _temp0 = intl.Intl.pluralLogic(
      count,
      locale: localeName,
      other: '$count 個のファイル',
    );
    return '$_temp0';
  }

  @override
  String storageDeviceFree(String size) {
    return 'このデバイスの空き容量：$size';
  }

  @override
  String get storageExplain => '受信ファイルはアプリ内に保管されます。ほかの場所に残すには「保存」を選択してください。';

  @override
  String get storageExplainDesktop =>
      '受信ファイルはアプリ内に保管されます。「名前を付けて保存」やドラッグで書き出せます。';

  @override
  String get storageExplainSaveAs =>
      '受信ファイルはアプリ内に保管されます。外部に保存するには「名前を付けて保存」を選択してください。';

  @override
  String get storageClearOld => '30 日以上前のファイルを削除';

  @override
  String get storageClearSaved => '保存済みのファイルを削除';

  @override
  String get storageClearOldTitle => '30 日以上前のファイルを削除しますか？';

  @override
  String get storageClearOldBody =>
      'このデバイスの FerryBeam に 30 日以上保管した送受信ファイルを削除します。ほかの場所に保存したファイルは残ります。';

  @override
  String get storageClearSavedTitle => 'FerryBeam 内のコピーを削除しますか？';

  @override
  String get storageClearSavedBody =>
      'ほかの場所に保存したファイルは残し、このデバイスの FerryBeam 内のコピーだけを削除します。';

  @override
  String storageFrees(String size) {
    return '空き容量が $size 増えます。';
  }

  @override
  String get storageClear => '削除';

  @override
  String storageCleared(String size) {
    return '$size の空き容量を確保しました';
  }

  @override
  String get storageNothing => '削除するファイルはありません。';

  @override
  String get storageClearFailed => 'ファイルを削除できませんでした。しばらくしてからもう一度お試しください。';

  @override
  String storageReminder(String size) {
    return 'FerryBeam が $size 使用しています。古いファイルは設定で削除できます。';
  }

  @override
  String get storageReminderLowDisk =>
      'このデバイスの空き容量が少なくなっています。FerryBeam で受信したファイルは設定で削除できます。';

  @override
  String get storageReminderAction => '空き容量を増やす';

  @override
  String get relayDownNotice =>
      'サーバーに接続できません。同じ Wi-Fi 上のデバイスか、Bluetooth がオンになっている近くのデバイスとだけやり取りできます。';

  @override
  String get relayDownAction => '設定を確認';

  @override
  String get showInFolder => 'フォルダに表示';

  @override
  String get settingsAutostartMac => 'ログイン時に開く';

  @override
  String get settingsAutostartHintMac => 'メニューバーで起動し、ウインドウを開かずに受信できます。';

  @override
  String get settingsAutostartLinux => 'サインイン時に起動';

  @override
  String get settingsAutostartHintLinux => 'バックグラウンドで起動し、ウィンドウを開かずに受信できます。';

  @override
  String get menuSettings => '設定…';

  @override
  String get menuFile => 'ファイル';

  @override
  String get menuCloseWindow => 'ウインドウを閉じる';

  @override
  String timelineOnline(int count) {
    return '$count 台のデバイスがオンライン';
  }

  @override
  String get timelineAllOffline => 'ほかのデバイスはすべてオフラインです';

  @override
  String get timelineNoDevices => 'ほかのデバイスはありません';

  @override
  String newEntries(int count) {
    String _temp0 = intl.Intl.pluralLogic(
      count,
      locale: localeName,
      other: '新着メッセージ $count 件',
    );
    return '$_temp0';
  }

  @override
  String get jumpToLatest => '最新に戻る';

  @override
  String picturesReceived(int done, int total) {
    return '$total 枚中 $done 枚を受信';
  }

  @override
  String picturesNotDownloaded(int count) {
    String _temp0 = intl.Intl.pluralLogic(
      count,
      locale: localeName,
      other: '$count 枚が未ダウンロード',
    );
    return '$_temp0';
  }

  @override
  String picturesGone(int count) {
    String _temp0 = intl.Intl.pluralLogic(
      count,
      locale: localeName,
      other: '$count 枚は利用できなくなりました',
    );
    return '$_temp0';
  }

  @override
  String picturesForward(int count) {
    return 'この $count 枚の画像を転送';
  }

  @override
  String picturesDelete(int count) {
    return 'この $count 枚の画像を削除';
  }

  @override
  String get platformWindows => 'Windows パソコン';

  @override
  String get platformMac => 'Mac';

  @override
  String get platformLinux => 'Linux パソコン';

  @override
  String get platformAndroid => 'Android スマートフォンまたはタブレット';

  @override
  String get platformIphone => 'iPhone または iPad';

  @override
  String get platformCli => 'コマンドラインプログラム';

  @override
  String get platformWeb => 'Web ブラウザ';

  @override
  String get detailStatus => '接続状態';

  @override
  String get detailLastSeen => '最終オンライン';

  @override
  String get removeDevice => 'デバイスを削除';

  @override
  String get showAll => 'すべて表示';

  @override
  String get fullText => '全文';

  @override
  String fileSendingTo(String device) {
    return '「$device」に送信中';
  }

  @override
  String get listSeparator => '、';

  @override
  String get done => '完了';

  @override
  String get navMessages => 'メッセージ';

  @override
  String get allDevices => 'すべてのデバイス';

  @override
  String get allDevicesHint => 'すべてのデバイスにまとめて送信';

  @override
  String get conversationNoMessages => 'メッセージはまだありません';

  @override
  String get conversationRemoved => '削除済み';

  @override
  String get conversationPin => 'ピン留め';

  @override
  String get conversationUnpin => 'ピン留めを解除';

  @override
  String get conversationPinned => 'ピン留め済み';

  @override
  String summaryFrom(String device, String text) {
    return '$device：$text';
  }

  @override
  String get summaryPicture => '画像';

  @override
  String composerHintTo(String device) {
    return '「$device」にメッセージを送信';
  }

  @override
  String get composerHintAll => 'すべてのデバイスに送信';

  @override
  String get composerAlone => 'デバイスを追加すると送信できます';

  @override
  String composerReadOnly(String device) {
    return '「$device」は削除済みのため送信できません。履歴は引き続き閲覧・削除できます。';
  }

  @override
  String get deleteConversation => '会話を削除';

  @override
  String deleteConversationTitle(String device) {
    return '「$device」との会話を削除しますか？';
  }

  @override
  String get deleteConversationBody =>
      'この会話のすべてのメッセージと、この会話で受信したファイルが、このデバイスから削除されます。この操作は取り消せません。ほかの場所に保存したファイルには影響しません。';

  @override
  String get deleteConversationConfirm => '削除';

  @override
  String get headerRemoved => 'デバイス一覧から外れています';

  @override
  String get conversationEmptyTitle => 'ここにはまだメッセージがありません';

  @override
  String conversationEmptyDevice(String device) {
    return 'ここで送信したテキストやファイルは「$device」にだけ届きます。';
  }

  @override
  String get conversationEmptyAll => 'すべてのデバイスにテキストやファイルをまとめて送信できます。';

  @override
  String get deliveryWaiting => 'オンラインになるのを待っています';

  @override
  String get deliverySent => '送信済み';

  @override
  String get deliveryDelivered => '配信済み';

  @override
  String get deliveryExpired => '期限切れ';

  @override
  String get deliveryRefused => '送信できませんでした';

  @override
  String get deliveryCancelled => 'キャンセル済み';

  @override
  String deliveryCount(int done, int total) {
    return '配信済み $done/$total';
  }

  @override
  String deliveryCountFailed(int count) {
    return '未配信 $count 台';
  }

  @override
  String get deliveryDetailsTitle => '配信状況';

  @override
  String get deleteHereTitle => 'このデバイスから削除しますか？';

  @override
  String get deleteHereBody =>
      'FerryBeam 内に保管されているファイルも削除されますが、ほかのデバイスにすでにあるものは残ります。';

  @override
  String get deleteEverywhere => 'すべてのデバイスから削除';

  @override
  String get deleteEverywhereTitle => 'すべてのデバイスから削除しますか？';

  @override
  String get deleteEverywhereBody =>
      'FerryBeam 内に保管されているファイルも削除され、まだ受信していないデバイスには届かなくなります。';

  @override
  String picturesDeleteTitle(int count) {
    return 'この $count 枚の画像をこのデバイスから削除しますか？';
  }

  @override
  String get picturesDeleteBody =>
      'FerryBeam 内に保管されているファイルも削除されますが、ほかのデバイスにすでにあるものは残ります。';

  @override
  String picturesDeleteEverywhere(int count) {
    return 'この $count 枚の画像をすべてのデバイスから削除';
  }

  @override
  String picturesDeleteEverywhereTitle(int count) {
    return 'この $count 枚の画像をすべてのデバイスから削除しますか？';
  }

  @override
  String get picturesDeleteEverywhereBody =>
      'FerryBeam 内に保管されているファイルも削除され、まだ受信していないデバイスには届かなくなります。';

  @override
  String messagesDeleteTitle(int count) {
    return '$count 件のメッセージをこのデバイスから削除しますか？';
  }

  @override
  String messagesDeleteEverywhereTitle(int count) {
    return '$count 件のメッセージをすべてのデバイスから削除しますか？';
  }

  @override
  String get targetTitle => 'どのデバイスに送信しますか？';

  @override
  String targetOne(String device) {
    return '「$device」に送信しますか？';
  }

  @override
  String targetDeviceCount(int count) {
    return '$count 台';
  }

  @override
  String targetFiles(int count, String size) {
    return '$count 個のファイル · $size';
  }

  @override
  String targetMessages(int count) {
    return '$count 件のメッセージ';
  }

  @override
  String dropToSendHintTo(String device) {
    return '「送信」を選ぶと「$device」に送信されます';
  }

  @override
  String get dropToSendHintAll => '「送信」を選ぶと、すべてのデバイスに送信されます';

  @override
  String dropToSendHintNow(String device) {
    return 'ファイルは「$device」に送信されます';
  }

  @override
  String get dropToSendHintChoose => 'ドロップ後に送信先のデバイスを選択';

  @override
  String get noOtherDevice => 'ほかのデバイスがまだありません。デバイスを追加してから送信してください。';

  @override
  String get sendMessage => 'メッセージを送信';

  @override
  String unreadCount(int count) {
    return '未読 $count 件';
  }

  @override
  String fileSourcesLeft(String device) {
    return '「$device」はデバイス一覧から外れたため、このファイルはダウンロードできません。';
  }

  @override
  String get settingsDeviceName => 'デバイス名';

  @override
  String get settingsFilesSection => 'ファイル';

  @override
  String get slowFilesTitle => '接続が低速なとき';

  @override
  String slowFilesAsk(String size) {
    return '$size 超で確認';
  }

  @override
  String get slowFilesAlways => '確認しない';

  @override
  String get slowFilesWait => '常に待つ';

  @override
  String get slowFilesAskHint => '高速接続を待ちます。「今すぐ受信」も選べます。';

  @override
  String get slowFilesAlwaysHint => '低速でも確認せずに受信します。';

  @override
  String get slowFilesWaitHint => 'ファイルは直接接続時のみ転送します。テキストは低速でも送れます。';

  @override
  String slowFilesCap(String cap) {
    return 'サーバー経由の転送は $cap までです。';
  }

  @override
  String get settingsMessagesSection => 'メッセージ';

  @override
  String get settingsEnterSends => 'Enter キーで送信';

  @override
  String get settingsEnterSendsOn => 'Shift+Enter で改行します。';

  @override
  String settingsEnterSendsOff(String keys) {
    return 'Enter で改行し、$keys で送信します。';
  }

  @override
  String get settingsNotifyMessages => '新着メッセージを通知';

  @override
  String get settingsNotifyMessagesOn => 'FerryBeam のウィンドウが前面にないときに表示します。';

  @override
  String get settingsNotifyMessagesOff => 'デバイス追加のリクエストは引き続き通知されます。';

  @override
  String get settingsNotificationContent => '通知に内容を表示';

  @override
  String get settingsNotificationContentOn => 'テキストやファイル名を表示します。';

  @override
  String get settingsNotificationContentOff => '送信元のデバイス名だけを表示します。';

  @override
  String get settingsAppearanceSection => '外観';

  @override
  String get settingsTheme => 'テーマ';

  @override
  String get settingsLanguage => '言語';

  @override
  String get followSystem => 'システムに合わせる';

  @override
  String get themeLight => 'ライト';

  @override
  String get themeDark => 'ダーク';

  @override
  String get advancedRestoreDefaults => '標準に戻す';

  @override
  String get advancedMailboxIntro =>
      'オフラインのデバイス宛ての暗号化されたメッセージを保管し、スマートフォンをスリープから復帰させます。接続サーバーとは別のサーバーです。';

  @override
  String get advancedMailboxAddress => 'アドレス';

  @override
  String get renameDuplicate => '同じ名前のデバイスがすでにあります';

  @override
  String get notifyNewMessage => '新着メッセージ';

  @override
  String updateBanner(String version) {
    return 'FerryBeam $version が利用できます。';
  }

  @override
  String get updateInstall => 'アップデート';

  @override
  String get updateLater => '後で';

  @override
  String updateDownloading(int percent) {
    return 'アップデートをダウンロード中… $percent%';
  }

  @override
  String get updateInstalling => 'インストール中です。FerryBeam は自動的に再起動します。';

  @override
  String get updateFailed => 'アップデートを完了できませんでした。しばらくしてからもう一度お試しください。';

  @override
  String get updateCheck => 'アップデートを確認';

  @override
  String get updateChecking => '確認中…';

  @override
  String get updateUpToDate => 'FerryBeam は最新の状態です。';

  @override
  String get updateCheckFailed => 'アップデートを確認できませんでした。接続を確認して、もう一度お試しください。';

  @override
  String updateAvailable(String version) {
    return 'バージョン $version が利用できます';
  }

  @override
  String get advancedUpdates => 'アップデート';

  @override
  String get autoUpdateCheck => 'アップデートを自動的に確認';

  @override
  String get autoUpdateCheckOn => '新しいバージョンが利用できるときにお知らせします。';

  @override
  String get autoUpdateCheckOff =>
      '重要なアップデートは引き続きお知らせします。「設定」>「FerryBeam について」で確認することもできます。';

  @override
  String updateBannerImportant(String version) {
    return '重要なアップデート：FerryBeam $version が利用できます。';
  }

  @override
  String updateBannerRequired(String version) {
    return '送信を続けるには、FerryBeam $version にアップデートしてください。';
  }

  @override
  String get updateRequiredNotice =>
      'このバージョンの FerryBeam では送信できなくなりました。送信を続けるには、アップデートしてください。';

  @override
  String get updateNotes => '更新内容';

  @override
  String updateNotesTitle(String version) {
    return '$version の更新内容';
  }

  @override
  String get plusCardBody => '転送が速く、ファイルも大きく';

  @override
  String get plusOn => 'Plus は有効です';

  @override
  String plusActiveUntil(String date) {
    return '$date まで有効';
  }

  @override
  String get plusHeadline => 'もっと速く、もっと大きく';

  @override
  String get plusTagline => '別々のネットワークでもスムーズ';

  @override
  String get plusFaster => '別のネットワークでも速い転送';

  @override
  String get plusFasterBody => 'デバイスが同じ Wi-Fi にないときも、ファイルが早く届きます。';

  @override
  String get plusLarger => 'より大きなファイル';

  @override
  String get plusLargerBody => 'デバイスが別々のネットワークにあるときも、より大きなファイルを送れます。';

  @override
  String get plusDevices => 'すべてのデバイスで使えます';

  @override
  String get plusDevicesBody => '一度有効にすると、追加したすべてのデバイスで使えます。';

  @override
  String get plusFreeNote => '同じ Wi-Fi なら、もともと最高速度で無料です。';

  @override
  String get plusHaveCode => 'アクティベーションコードを入力';

  @override
  String plusFilesUpTo(String size) {
    return '$size までのファイル';
  }

  @override
  String get plusOnDevices => 'すべてのデバイスで使えます';

  @override
  String get plusAnotherCode => '別のコードを入力';

  @override
  String get plusCode => 'アクティベーションコード';

  @override
  String get plusAddCode => '別のコードで期間を延長できます。';

  @override
  String get plusTurnOn => 'Plus を有効にする';

  @override
  String get plusExtend => 'Plus を延長する';

  @override
  String get plusCodeInvalid => 'このコードは使用できません。入力ミス、期限切れ、または使用済みの可能性があります。';

  @override
  String get plusCodeFailed =>
      'コードを確認できませんでした。インターネット接続を確認して、しばらくしてからもう一度お試しください。';

  @override
  String get plusActivated => 'ほかのデバイスでも自動的に有効になります。';
}
