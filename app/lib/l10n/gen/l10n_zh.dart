// ignore: unused_import
import 'package:intl/intl.dart' as intl;

import 'l10n.dart';

// ignore_for_file: type=lint

/// The translations for Chinese (`zh`).
class L10nZh extends L10n {
  L10nZh([String locale = 'zh']) : super(locale);

  @override
  String get navDevices => '设备';

  @override
  String get navSettings => '设置';

  @override
  String lastSeen(String ago) {
    return '上次在线：$ago';
  }

  @override
  String get today => '今天';

  @override
  String get yesterday => '昨天';

  @override
  String get agoJustNow => '刚刚';

  @override
  String agoMinutes(int n) {
    return '$n 分钟前';
  }

  @override
  String agoHours(int n) {
    return '$n 小时前';
  }

  @override
  String agoDays(int n) {
    return '$n 天前';
  }

  @override
  String remainingSeconds(int n) {
    return '剩余 $n 秒';
  }

  @override
  String remainingMinutes(int n) {
    return '剩余 $n 分钟';
  }

  @override
  String remainingHours(int n) {
    return '剩余 $n 小时';
  }

  @override
  String get thisDevice => '此设备';

  @override
  String get removedDevice => '已移除的设备';

  @override
  String otherDevices(int count) {
    String _temp0 = intl.Intl.pluralLogic(
      count,
      locale: localeName,
      other: '其他设备（$count）',
      zero: '其他设备',
    );
    return '$_temp0';
  }

  @override
  String get cancel => '取消';

  @override
  String get close => '关闭';

  @override
  String get save => '保存';

  @override
  String get change => '更改';

  @override
  String get copy => '复制';

  @override
  String get copied => '已复制';

  @override
  String get delete => '删除';

  @override
  String get startFailed => 'FerryBeam 无法启动。';

  @override
  String uploadCount(int count) {
    return '正在发送 $count 个文件';
  }

  @override
  String preparingSend(int done, int total, int percent) {
    return '正在准备发送：第 $done 个，共 $total 个 · $percent%';
  }

  @override
  String preparingSendOne(int percent) {
    return '正在准备发送 · $percent%';
  }

  @override
  String get preparingTitle => '正在准备发送';

  @override
  String get startFailedStorage => '此设备上保存的数据已损坏，或当前版本无法读取，因此无法打开。';

  @override
  String get startFailedKeychain =>
      'FerryBeam 无法从此 Mac 的钥匙串中读取用于保护设备身份的密钥。请确认已登录并解锁此 Mac，然后重新打开 FerryBeam。';

  @override
  String get startFailedIdentityKey =>
      '此设备的身份信息与此 Mac 钥匙串中保存的密钥不匹配，FerryBeam 无法打开。重置此 Mac 的钥匙串后可能出现这种情况。你可以将此 Mac 作为新设备重新开始。';

  @override
  String get startFailedKeychainPhone =>
      'FerryBeam 无法从此 iPhone 的钥匙串中读取用于保护设备身份的密钥。如果 iPhone 刚重新启动，请先解锁一次，然后重新打开 FerryBeam。';

  @override
  String get startFailedIdentityKeyPhone =>
      '此设备的身份信息与此 iPhone 钥匙串中保存的密钥不匹配，FerryBeam 无法打开。更换 iPhone 或从备份恢复后可能出现这种情况。你可以将此 iPhone 作为新设备重新开始。';

  @override
  String get resetData => '清除此设备的数据并重新开始';

  @override
  String get resetDataTitle => '清除此设备的数据？';

  @override
  String get resetDataBody =>
      'FerryBeam 在此设备上保存的记录、设置和接收的文件都将被删除，且无法恢复。已保存到其他位置的文件不受影响。之后需要与其他设备重新配对。';

  @override
  String get resetAsNewDevice => '清除此设备的数据，作为新设备重新开始';

  @override
  String get resetAsNewDevicePhone => '清除此设备的数据，作为新设备重新开始';

  @override
  String get resetAsNewDeviceTitle => '作为新设备重新开始？';

  @override
  String get resetAsNewDeviceBody =>
      'FerryBeam 在此设备上保存的记录、设置和接收的文件都将被删除，且无法恢复。已保存到其他位置的文件不受影响。之后需要与其他设备重新配对。建议先在另一台设备的设备列表中移除此设备。';

  @override
  String get resetAsNewDeviceConfirm => '清除并重新开始';

  @override
  String get resetDevice => '重置此设备';

  @override
  String get resetDeviceTitle => '重置此设备？';

  @override
  String get resetDeviceBody =>
      '此设备将离开你的其他设备，FerryBeam 在此设备上保存的记录、设置和接收的文件都将被删除，且无法恢复。已保存到其他位置的文件不受影响。之后如需在此使用 FerryBeam，需要重新配对。';

  @override
  String get resetDeviceConfirm => '重置';

  @override
  String get clear => '清除';

  @override
  String get relayOfficial => 'FerryBeam 官方中转';

  @override
  String get relayIroh => 'iroh 公共中转';

  @override
  String get relayIrohBody =>
      '由 FerryBeam 所用联网组件 iroh 的开发方免费提供。有速度限制，不保证持续可用，适合试用。';

  @override
  String get relayCustom => '自定义中转';

  @override
  String get relayCustomBody => '使用你自己部署的中转服务器。';

  @override
  String get relayCustomUse => '使用此地址';

  @override
  String get relayCustomTest => '测试连接';

  @override
  String get relayUrlEmpty => '请输入中转服务器的地址。';

  @override
  String get relayUrlNotHttps =>
      '地址须以 https:// 开头，例如 https://relay.example.com';

  @override
  String get relayUrlInvalid => '网址无效。';

  @override
  String get relayUrlHasQuery => '请删除地址中 ? 或 # 及其后的内容。';

  @override
  String get relayTesting => '正在测试…';

  @override
  String relayTestOk(int ms) {
    return '连接正常，响应时间 $ms 毫秒。';
  }

  @override
  String get relayTestNotFound => '找不到此域名。';

  @override
  String get relayTestTimeout => '6 秒内未收到响应。';

  @override
  String get relayTestCertificate => '证书无效，无法建立安全连接。';

  @override
  String relayTestStatus(int status) {
    return '服务器已响应（$status），但似乎不是中转服务器。';
  }

  @override
  String get relayTestUnreachable => '无法连接到此服务器。';

  @override
  String get relaySwitchNote => '切换后，所有连接将中断几秒，随后自动重新连接。';

  @override
  String get relaySwitchTitle => '立即切换中转服务器？';

  @override
  String get relaySwitchBusy => '有文件正在传输。切换时连接将中断几秒，传输会暂停，并在重新连接后从中断处继续。';

  @override
  String get relaySwitchConfirm => '切换';

  @override
  String get errInsufficientSpace => '磁盘空间不足。请释放空间后选择“重试”，传输将从中断处继续。';

  @override
  String get errTooLarge => '此文件超过 64 GiB 的单个文件大小上限，无法传输。';

  @override
  String get fileHashMismatch => '接收的内容与原文件不一致，已丢弃。可以重试。';

  @override
  String get changeSetting => '更改设置';

  @override
  String get connectionCustom => '自定义';

  @override
  String get advancedSettings => '高级设置';

  @override
  String get advancedServer => '连接服务器';

  @override
  String get advancedServerIntro =>
      '两台设备不在同一网络时，通过此服务器（中转）找到对方并传输数据。服务器仅转发加密后的数据，无法查看内容。';

  @override
  String get relayOfficialBody => '由 FerryBeam 运营，有速度限制，仅转发加密后的数据。';

  @override
  String get serverLanOnly => '不连接，仅局域网';

  @override
  String get serverLanOnlyBody =>
      '不连接任何服务器，仅可与同一 Wi-Fi 或局域网中的设备，以及附近已打开蓝牙的设备互传。';

  @override
  String get diagTitle => '连接诊断';

  @override
  String get diagEntryHint => '中转状态、与各设备之间的连接路径，以及网络日志。';

  @override
  String get diagStatus => '当前状态';

  @override
  String get diagRelaySetting => '中转设置';

  @override
  String get diagRelayUrl => '中转地址';

  @override
  String get diagRelayConnection => '中转连接';

  @override
  String get diagConnected => '已连接';

  @override
  String get diagNotConnected => '未连接';

  @override
  String get diagDevices => '设备';

  @override
  String get diagNoDevices => '暂无其他设备';

  @override
  String get diagPeerOffline => '离线';

  @override
  String get diagPeerDirect => '直连';

  @override
  String get diagPeerRelay => '中转';

  @override
  String get diagPeerBluetooth => '蓝牙';

  @override
  String get diagLog => '日志（最新在前）';

  @override
  String get diagCopyLog => '复制日志';

  @override
  String get diagLogEmpty => '暂无日志。';

  @override
  String get routeDirect => '已连接';

  @override
  String get routeRelay => '已连接，速度较慢';

  @override
  String get routeBluetooth => '已连接，速度较慢';

  @override
  String get routeOffline => '未连接';

  @override
  String get routeDirectDetail => '两台设备已直接连接，全速传输。';

  @override
  String get routeRelayDetail => '通过服务器连接，速度较慢。连接到同一 Wi-Fi 后更快。';

  @override
  String get routeBluetoothDetail => '通过蓝牙连接，速度较慢。连接到同一 Wi-Fi 后更快。';

  @override
  String get routeOfflineDetail => '无法连接。请确认该设备已打开 FerryBeam 并已联网，或在附近且已打开蓝牙。';

  @override
  String get routeRelayDetailWeb => '通过服务器连接。网页浏览器始终这样连接，传输文件比应用之间慢。';

  @override
  String get routeOfflineDetailWeb => '无法连接。只有在该浏览器中打开 FerryBeam 网页并已联网时才能连接。';

  @override
  String get useRelay => '立即传输（较慢）';

  @override
  String fileSlowQuestion(String eta) {
    return '文件较大，当前线路较慢，预计需要 $eta。连接到更快的线路后将自动传输。';
  }

  @override
  String get fileWaitingFaster => '正在等待更快的线路，连接后将自动继续。';

  @override
  String get fileWaitingFasterSetting => '正在等待直接连接。按当前设置，文件仅在两台设备直接连接时传输。';

  @override
  String get fileTooLargeForSlowLine =>
      '此文件过大，无法通过当前线路传输。将两台设备连接到同一 Wi-Fi 后，传输将自动开始。';

  @override
  String fileSlowEta(String eta) {
    return '当前线路较慢，预计还需 $eta。连接到同一 Wi-Fi 可加快速度。';
  }

  @override
  String get fileSlowLong => '当前线路较慢，可能需要较长时间。连接到同一 Wi-Fi 可加快速度。';

  @override
  String fileSlowEtaWeb(String eta) {
    return '对方是网页浏览器，传输较慢，预计还需 $eta。';
  }

  @override
  String get fileSlowLongWeb => '对方是网页浏览器，传输较慢，可能需要较长时间。';

  @override
  String fileSlowQuestionWeb(String eta) {
    return '文件较大，且来自网页浏览器，传输较慢，预计需要 $eta。选择“立即传输（较慢）”后才会传输。';
  }

  @override
  String get fileWaitingWeb => '对方是网页浏览器，传输始终较慢。选择“立即传输（较慢）”后才会传输。';

  @override
  String get fileTooLargeWeb => '此文件过大，无法与网页版互传。请在那台设备上改用 FerryBeam 应用发送。';

  @override
  String get fileDirectOnlyWeb => '无法接收此文件。按当前设置，文件仅在直连时传输，而网页浏览器无法直连。';

  @override
  String get etaUnderMinute => '不到 1 分钟';

  @override
  String etaMinutes(int n) {
    return '$n 分钟';
  }

  @override
  String etaHours(int n) {
    return '$n 小时';
  }

  @override
  String get etaLong => '较长时间';

  @override
  String get pairCopyTicket => '复制配对码';

  @override
  String get pairHowTo => '在两台设备上打开“添加设备”，用一台扫描另一台的二维码，或粘贴其配对码。';

  @override
  String get pairCodeHidden => '配对码，已隐藏一部分';

  @override
  String get pairAdd => '添加';

  @override
  String get pairAdding => '正在添加';

  @override
  String pairAdded(String device) {
    return '已添加“$device”';
  }

  @override
  String get pairTicketCopied => '配对码已复制';

  @override
  String get pairTicketFailed => '无法生成配对码。请重试。';

  @override
  String get pairOrPaste => '粘贴另一台设备的配对码';

  @override
  String get pairInvalidTicket => '这不是 FerryBeam 配对码。请在另一台设备上重新复制。';

  @override
  String get pairJoinFailed =>
      '无法连接另一台设备。请确认该设备仍停留在“添加设备”页面，并将两台设备连接到同一 Wi-Fi，或靠近并打开蓝牙。';

  @override
  String get pairJoinFailedBluetooth =>
      '这台设备没有联网，只能用蓝牙寻找另一台设备，但没有找到。请让两台设备靠近，确认两边都打开了蓝牙，并让另一台设备停留在“添加设备”页面。';

  @override
  String get pairRequestBody => '仅当你刚刚在该设备上粘贴了此设备的配对码时，才选择“允许”。';

  @override
  String get scanNoPermission => '扫描二维码需要使用摄像头。请在系统设置中允许访问，或改为粘贴配对码。';

  @override
  String get scanUnavailable => '摄像头不可用。请改为粘贴配对码。';

  @override
  String get errDetails => '详细信息';

  @override
  String get errGeneric => '出现问题，操作未完成。请稍后重试。';

  @override
  String get errInvalidArgument => '操作未完成：部分内容不符合要求。请检查后重试。';

  @override
  String get errTicketExpired => '配对码已过期。请重新扫描或复制。';

  @override
  String get errTicketRefused => '配对码无效，可能已使用或已失效。请重新扫描或复制。';

  @override
  String get errPairingRejected => '另一台设备拒绝了加入请求。';

  @override
  String get errPairingTimeout => '另一台设备未响应。请在该设备上选择“允许”，然后重试。';

  @override
  String get errPairingInterrupted =>
      '和另一台设备的连接断开了，配对没有完成。请让另一台设备停留在“添加设备”页面，再试一次。';

  @override
  String get errPairingInterruptedBluetooth =>
      '和另一台设备的蓝牙连接断开了，配对没有完成。请让两台设备靠近一些，再试一次。';

  @override
  String get errPairingBusy => '还有一次添加设备在进行中，请等几秒再试。';

  @override
  String get errNotMember => '该设备已不在你的设备列表中。';

  @override
  String get errNotFound => '找不到此内容，可能已被删除。';

  @override
  String get errInvalidState => '目前无法执行此操作。请稍后重试。';

  @override
  String get errAlreadyRunning => 'FerryBeam 已在运行。请先关闭另一个 FerryBeam。';

  @override
  String get errTooLargeGeneric => '内容过大，无法发送。';

  @override
  String get errSourceGone => '原文件已被移动或删除，无法传输。';

  @override
  String get errIdentity => '无法读取此设备的身份信息。';

  @override
  String get errKeychainUnavailable => '无法从钥匙串中读取用于保护此设备身份的密钥。';

  @override
  String get errIdentityKeyMismatch => '此设备的身份信息与钥匙串中保存的密钥不匹配。';

  @override
  String get errStorage => '无法读取此设备上保存的数据。';

  @override
  String get errIo => '读写文件时出错。请确认存储空间充足，且保存位置可写入。';

  @override
  String get errNetwork => '网络连接出现问题。请检查网络后重试。';

  @override
  String get errProtocol =>
      '无法识别另一台设备发来的数据，两台设备的 FerryBeam 版本可能不同。请将两台设备都更新到最新版本。';

  @override
  String get errCrypto => '收到的一项内容无法通过验证，已忽略。';

  @override
  String get errUnsupported => '此功能暂不可用。';

  @override
  String get errShutdown => 'FerryBeam 正在关闭。';

  @override
  String get errNoSource => '目前没有设备可以提供此文件。发送此文件的设备上线后将自动继续。';

  @override
  String get errMailboxFull => '有一台设备长时间未上线，暂时无法为其保存更多内容。该设备上线后将自动同步，无需任何操作。';

  @override
  String get errMailboxForbidden =>
      '有一台设备暂时无法接收新内容。该设备与此设备连接后将自动同步；如果该设备已被移除，可忽略此提示。';

  @override
  String get removedBanner => '此设备已不再与你的其他设备配对，已有的内容仍然保留。重新添加即可继续使用。';

  @override
  String get gotIt => '好';

  @override
  String removing(String device) {
    return '正在移除“$device”…';
  }

  @override
  String removedDone(String device) {
    return '已移除“$device”';
  }

  @override
  String get pairNoNetwork => '未连接网络，且无法使用蓝牙。请连接网络，或在系统设置中允许 FerryBeam 使用蓝牙。';

  @override
  String get pairInviteNoNetwork =>
      '未连接网络，且无法使用蓝牙，其他设备无法连接此设备。请连接网络，或在系统设置中允许 FerryBeam 使用蓝牙。';

  @override
  String get errRemoved => '此设备已不再与你的其他设备配对。重新添加即可继续使用。';

  @override
  String get errRemoveFailed => '无法移除该设备。请稍后重试。';

  @override
  String get retry => '重试';

  @override
  String get view => '查看';

  @override
  String get moreActions => '更多';

  @override
  String get attachFiles => '添加文件';

  @override
  String get pickPhotos => '照片';

  @override
  String get pickFiles => '文件';

  @override
  String get photosAsOriginals => '照片按原图发送';

  @override
  String get photosAsOriginalsHint => '不转换格式，不缩小';

  @override
  String get send => '发送';

  @override
  String get removeAttachment => '移除';

  @override
  String get sentText => '已发送';

  @override
  String sentFiles(int count) {
    return '已发送 $count 个文件';
  }

  @override
  String get dropToSend => '松开即发送';

  @override
  String get dropToAdd => '松开以添加文件';

  @override
  String get loadingOlder => '正在加载更早的内容';

  @override
  String get addDevice => '添加设备';

  @override
  String get emptyAloneTitle => '添加第二台设备';

  @override
  String get emptyAloneBody => 'FerryBeam 用于在你自己的设备之间传输文字和文件，至少需要两台设备。';

  @override
  String get download => '下载';

  @override
  String get resume => '继续下载';

  @override
  String filePartial(String progress) {
    return '已下载 $progress';
  }

  @override
  String fileWaitingFor(String device) {
    return '等待“$device”上线';
  }

  @override
  String fileSaved(String size) {
    return '$size，已收到';
  }

  @override
  String fileSentFromHere(String size) {
    return '$size，从此设备发出';
  }

  @override
  String fileSourceGone(String device) {
    return '原文件在“$device”上已被移动或删除';
  }

  @override
  String get fileFailed => '下载已中断';

  @override
  String get devicesEmpty => '目前只有此设备。';

  @override
  String get devicesFootnote => '消息仅发送到你选择的设备，不会发往其他位置。';

  @override
  String get deviceId => '设备 ID';

  @override
  String get rename => '重命名';

  @override
  String get renameTitle => '重命名此设备';

  @override
  String get renameHint => '例如：书房台式机';

  @override
  String get remove => '移除';

  @override
  String removeTitle(String device) {
    return '移除“$device”？';
  }

  @override
  String get removeBody =>
      '该设备将不再接收新内容，也无法再与你的其他设备同步。该设备上已保存的内容不会被删除。在极少数情况下，此设备之后可能需要重新配对。';

  @override
  String get pairScan => '扫描二维码';

  @override
  String pairRequestTitle(String device) {
    return '“$device”请求加入';
  }

  @override
  String get pairAccept => '允许';

  @override
  String get pairReject => '拒绝';

  @override
  String get scanHint => '将摄像头对准另一台设备上显示的二维码';

  @override
  String get settingsAutoDownload => '自动下载';

  @override
  String get settingsAutoDownloadHint => '超过此大小的文件，需选择“下载”后才开始下载。';

  @override
  String get settingsAutoDownloadHintAll => '所有文件收到后自动下载。';

  @override
  String get settingsAutoDownloadHintNever => '文件需选择“下载”后才开始下载。';

  @override
  String get autoDownloadNever => '不自动下载';

  @override
  String get autoDownloadAlways => '不限大小';

  @override
  String autoDownloadUpTo(String size) {
    return '不超过 $size';
  }

  @override
  String get settingsServerUrl => '信箱与推送服务器';

  @override
  String get settingsServerUrlHint => '输入自建 ferrybeam-server 的地址。留空则使用默认服务器。';

  @override
  String get settingsDefault => '默认';

  @override
  String get settingsUseDefault => '恢复默认';

  @override
  String get settingsUrlInvalid => '请输入以 https:// 开头的地址';

  @override
  String get settingsAutostart => '开机时启动';

  @override
  String get settingsAutostartHint => '启动后驻留在托盘中，无需打开窗口即可接收。';

  @override
  String get settingsAboutSection => '关于';

  @override
  String settingsVersion(String version) {
    return '版本 $version';
  }

  @override
  String get settingsLicenses => '开源许可';

  @override
  String get trayShow => '打开 FerryBeam';

  @override
  String get trayQuit => '退出';

  @override
  String notifyItems(int count) {
    return '$count 条新消息';
  }

  @override
  String get notifySaved => '文件已保存';

  @override
  String transferCount(int count) {
    return '$count 个文件';
  }

  @override
  String get transferWaiting => '等待连接';

  @override
  String get fileSaveAs => '另存为…';

  @override
  String get fileSave => '保存';

  @override
  String get fileOpenWith => '用其他应用打开';

  @override
  String get fileOpenFailed => '无法打开此文件。';

  @override
  String get fileNoAppTitle => '此设备无法打开此文件';

  @override
  String get fileNoAppBody => '此设备上没有可显示此类文件的应用。你可以尝试用其他应用打开，或保存该文件。';

  @override
  String get fileProgramTitle => '此文件可能是程序';

  @override
  String get fileProgramBody =>
      '打开此文件会在电脑上运行程序，因此 FerryBeam 不会代为打开。如果确定文件安全，可在文件夹中找到它并自行打开。Windows 可能会再次提示确认。';

  @override
  String get fileProgramBodyLinux =>
      '打开此文件会在电脑上运行程序，因此 FerryBeam 不会代为打开。如果确定文件安全，可在文件夹中找到它并自行打开。';

  @override
  String get fileSavedDone => '已保存';

  @override
  String get fileSavedToPhotos => '已存储到“照片”';

  @override
  String get fileSaveFailed => '无法保存此文件。';

  @override
  String exportFreeSpace(String size) {
    return '已保存。是否从 FerryBeam 中删除此文件，以释放 $size 空间？';
  }

  @override
  String get keepInFerryBeam => '保留';

  @override
  String get deleteFromFerryBeam => '从 FerryBeam 删除';

  @override
  String get fileRemovedLocal => '已从 FerryBeam 删除';

  @override
  String get fileRemoveFailed => '无法删除此文件。请稍后重试。';

  @override
  String imageCounter(int index, int count) {
    return '第 $index 张，共 $count 张';
  }

  @override
  String get imagePrevious => '上一张';

  @override
  String get imageNext => '下一张';

  @override
  String get imageUnreadable => '无法在此处显示此图片。';

  @override
  String get imageOpenInSystem => '在系统中查看';

  @override
  String get share => '共享';

  @override
  String get saveToPhotos => '存储到“照片”';

  @override
  String get imageCopy => '复制图片';

  @override
  String get imageCopied => '已复制图片';

  @override
  String get imageCopyFailed => '无法复制此图片。';

  @override
  String get settingsStorageSection => '存储空间';

  @override
  String storageUsed(String size) {
    return 'FerryBeam 已占用 $size';
  }

  @override
  String get storageUnknown => '暂时无法获取 FerryBeam 占用的空间。';

  @override
  String storageFileCount(int count) {
    String _temp0 = intl.Intl.pluralLogic(
      count,
      locale: localeName,
      other: '$count 个文件',
    );
    return '$_temp0';
  }

  @override
  String storageDeviceFree(String size) {
    return '此设备剩余 $size';
  }

  @override
  String get storageExplain => '接收的文件保存在 FerryBeam 中。如需存放到其他位置，请在文件上选择“保存”。';

  @override
  String get storageExplainDesktop =>
      '接收的文件保存在 FerryBeam 中。如需存放到其他位置，请在文件上选择“另存为”，或将文件拖到桌面或文件夹中。';

  @override
  String get storageExplainSaveAs =>
      '接收的文件保存在 FerryBeam 中。如需存放到其他位置，请在文件上选择“另存为”。';

  @override
  String get storageClearOld => '清理 30 天前的文件';

  @override
  String get storageClearSaved => '清理所有已保存的文件';

  @override
  String get storageClearOldTitle => '清理 30 天前的文件？';

  @override
  String get storageClearOldBody =>
      '30 天前接收的文件将从此设备的 FerryBeam 中删除。你另行保存的副本不受影响。';

  @override
  String get storageClearSavedTitle => '清理所有已保存的文件？';

  @override
  String get storageClearSavedBody =>
      '已保存到其他位置的文件将从此设备的 FerryBeam 中删除。你保存的副本不受影响。';

  @override
  String storageFrees(String size) {
    return '可释放 $size。';
  }

  @override
  String get storageClear => '清理';

  @override
  String storageCleared(String size) {
    return '已释放 $size';
  }

  @override
  String get storageNothing => '没有需要清理的文件。';

  @override
  String get storageClearFailed => '清理失败。请稍后重试。';

  @override
  String storageReminder(String size) {
    return 'FerryBeam 已占用 $size。可在“设置”中清理旧文件。';
  }

  @override
  String get storageReminderLowDisk =>
      '此设备的存储空间即将用尽。可在“设置”中清理 FerryBeam 接收的文件。';

  @override
  String get storageReminderAction => '前往清理';

  @override
  String get relayDownNotice => '无法连接到服务器。目前仅可与同一 Wi-Fi 下的设备，或附近已打开蓝牙的设备互传。';

  @override
  String get relayDownAction => '查看设置';

  @override
  String get showInFolder => '在文件夹中显示';

  @override
  String get settingsAutostartMac => '登录时打开';

  @override
  String get settingsAutostartHintMac => '启动后驻留在菜单栏中，无需打开窗口即可接收。';

  @override
  String get settingsAutostartLinux => '登录时启动';

  @override
  String get settingsAutostartHintLinux => '启动后在后台运行，无需打开窗口即可接收。';

  @override
  String get menuSettings => '设置…';

  @override
  String get menuFile => '文件';

  @override
  String get menuCloseWindow => '关闭窗口';

  @override
  String timelineOnline(int count) {
    return '$count 台设备在线';
  }

  @override
  String get timelineAllOffline => '其他设备均不在线';

  @override
  String get timelineNoDevices => '暂无其他设备';

  @override
  String newEntries(int count) {
    String _temp0 = intl.Intl.pluralLogic(
      count,
      locale: localeName,
      other: '$count 条新消息',
    );
    return '$_temp0';
  }

  @override
  String get jumpToLatest => '回到最新';

  @override
  String picturesReceived(int done, int total) {
    return '已收到 $done / $total';
  }

  @override
  String picturesNotDownloaded(int count) {
    String _temp0 = intl.Intl.pluralLogic(
      count,
      locale: localeName,
      other: '$count 张未下载',
    );
    return '$_temp0';
  }

  @override
  String picturesGone(int count) {
    String _temp0 = intl.Intl.pluralLogic(
      count,
      locale: localeName,
      other: '$count 张已无法查看',
    );
    return '$_temp0';
  }

  @override
  String picturesDelete(int count) {
    return '删除这 $count 张图片';
  }

  @override
  String get platformWindows => 'Windows 电脑';

  @override
  String get platformMac => 'Mac';

  @override
  String get platformLinux => 'Linux 电脑';

  @override
  String get platformAndroid => 'Android 手机或平板';

  @override
  String get platformIphone => 'iPhone 或 iPad';

  @override
  String get platformCli => '命令行程序';

  @override
  String get platformWeb => '网页浏览器';

  @override
  String get detailStatus => '连接状态';

  @override
  String get detailLastSeen => '上次在线';

  @override
  String get removeDevice => '移除设备';

  @override
  String get showAll => '显示全部';

  @override
  String get fullText => '全文';

  @override
  String fileSendingTo(String device) {
    return '正在发送给$device';
  }

  @override
  String get listSeparator => '、';

  @override
  String get done => '完成';

  @override
  String get navMessages => '消息';

  @override
  String get allDevices => '所有设备';

  @override
  String get allDevicesHint => '同时发送给所有设备';

  @override
  String get conversationNoMessages => '暂无消息';

  @override
  String get conversationRemoved => '已移除';

  @override
  String summaryFrom(String device, String text) {
    return '$device：$text';
  }

  @override
  String get summaryPicture => '图片';

  @override
  String composerHintTo(String device) {
    return '发送给“$device”';
  }

  @override
  String get composerHintAll => '发送给所有设备';

  @override
  String get composerAlone => '添加设备后即可发送';

  @override
  String composerReadOnly(String device) {
    return '“$device”已不在你的设备中，无法再向其发送内容。此处的内容仍可查看和删除。';
  }

  @override
  String get deleteConversation => '删除此对话';

  @override
  String deleteConversationTitle(String device) {
    return '删除与“$device”的对话？';
  }

  @override
  String get deleteConversationBody =>
      '此对话中的所有消息和收到的文件都会从此设备上删除，且无法恢复。已保存到其他位置的文件不受影响。';

  @override
  String get deleteConversationConfirm => '删除';

  @override
  String get headerRemoved => '已不在你的设备中';

  @override
  String get conversationEmptyTitle => '此处暂无消息';

  @override
  String conversationEmptyDevice(String device) {
    return '在此处发送的文字和文件仅发送给“$device”。';
  }

  @override
  String get conversationEmptyAll => '在此处发送的文字和文件将同时发送给你的所有设备。';

  @override
  String get deliveryWaiting => '等待对方上线';

  @override
  String get deliverySent => '已发出';

  @override
  String get deliveryDelivered => '已送达';

  @override
  String get deliveryExpired => '未送达';

  @override
  String get deliveryRefused => '发送失败';

  @override
  String get deliveryCancelled => '已取消';

  @override
  String deliveryCount(int done, int total) {
    return '已送达 $done/$total';
  }

  @override
  String deliveryCountFailed(int count) {
    return '$count 台未送达';
  }

  @override
  String get deliveryDetailsTitle => '送达情况';

  @override
  String get deleteEverywhere => '从所有设备删除';

  @override
  String get deleteEverywhereTitle => '从所有设备删除？';

  @override
  String get deleteEverywhereBody =>
      '此内容将从此设备和已收到它的设备上删除，FerryBeam 中的文件也将一并删除。尚未收到的设备将不再收到。你另行保存的副本不受影响。';

  @override
  String picturesDeleteEverywhere(int count) {
    return '从所有设备删除这 $count 张图片';
  }

  @override
  String picturesDeleteEverywhereTitle(int count) {
    return '从所有设备删除这 $count 张图片？';
  }

  @override
  String get picturesDeleteEverywhereBody =>
      '这些图片将从此设备和已收到它们的设备上删除，FerryBeam 中的相应文件也将一并删除。你另行保存的副本不受影响。';

  @override
  String get targetTitle => '发送给哪台设备？';

  @override
  String targetOne(String device) {
    return '发送给“$device”？';
  }

  @override
  String targetAllBody(int count) {
    return '同时发送给 $count 台设备';
  }

  @override
  String dropToSendHintTo(String device) {
    return '再按发送，发给“$device”';
  }

  @override
  String get dropToSendHintAll => '再按发送，发给所有设备';

  @override
  String dropToSendHintNow(String device) {
    return '文件将发送给“$device”';
  }

  @override
  String get dropToSendHintChoose => '松开后选择接收设备';

  @override
  String get noOtherDevice => '暂无其他设备。请先添加设备，然后发送。';

  @override
  String get sendMessage => '发送消息';

  @override
  String unreadCount(int count) {
    return '$count 条未读';
  }

  @override
  String fileSourcesLeft(String device) {
    return '“$device”已不在你的设备中，无法再下载此文件。';
  }

  @override
  String get settingsDeviceName => '设备名称';

  @override
  String get settingsFilesSection => '文件';

  @override
  String get slowFilesTitle => '连接较慢时';

  @override
  String slowFilesAsk(String size) {
    return '超过 $size 时询问';
  }

  @override
  String get slowFilesAlways => '不询问';

  @override
  String get slowFilesWait => '一律等待';

  @override
  String get slowFilesAskHint => '较小的文件立即传输；更大的文件等待更快的连接，也可在文件上选择“立即传输（较慢）”。';

  @override
  String get slowFilesAlwaysHint => '所有文件立即传输，只是速度较慢。';

  @override
  String get slowFilesWaitHint => '文件等到连接变快再传输，例如连上同一 Wi-Fi 时。文字不受影响。';

  @override
  String slowFilesCap(String cap) {
    return '超过 $cap 的文件始终等待更快的连接。';
  }

  @override
  String get settingsMessagesSection => '消息';

  @override
  String get settingsEnterSends => '按 Enter 发送';

  @override
  String get settingsEnterSendsOn => 'Shift+Enter 换行。';

  @override
  String settingsEnterSendsOff(String keys) {
    return 'Enter 换行，$keys 发送。';
  }

  @override
  String get settingsNotifyMessages => '新消息通知';

  @override
  String get settingsNotifyMessagesOn => 'FerryBeam 窗口不在前台时显示。';

  @override
  String get settingsNotifyMessagesOff => '添加设备的请求仍会通知。';

  @override
  String get settingsNotificationContent => '通知中显示内容';

  @override
  String get settingsNotificationContentOn => '通知显示文字内容或文件名。';

  @override
  String get settingsNotificationContentOff => '通知只显示来自哪台设备。';

  @override
  String get settingsAppearanceSection => '外观';

  @override
  String get settingsTheme => '主题';

  @override
  String get settingsLanguage => '语言';

  @override
  String get followSystem => '跟随系统';

  @override
  String get themeLight => '浅色';

  @override
  String get themeDark => '深色';

  @override
  String get advancedRestoreDefaults => '恢复默认';

  @override
  String get advancedMailboxIntro => '为暂时离线的设备保存加密消息，并唤醒手机。它与连接服务器是两个不同的服务器。';

  @override
  String get advancedMailboxAddress => '地址';

  @override
  String get renameDuplicate => '已有设备使用这个名字';

  @override
  String get notifyNewMessage => '新消息';

  @override
  String updateBanner(String version) {
    return 'FerryBeam $version 已发布。';
  }

  @override
  String get updateInstall => '更新';

  @override
  String get updateLater => '稍后';

  @override
  String updateDownloading(int percent) {
    return '正在下载更新… $percent%';
  }

  @override
  String get updateInstalling => '正在安装，FerryBeam 会自动重新打开。';

  @override
  String get updateFailed => '更新没有成功，请稍后再试。';

  @override
  String get updateCheck => '检查更新';

  @override
  String get updateChecking => '正在检查…';

  @override
  String get updateUpToDate => '已是最新版本。';

  @override
  String get updateCheckFailed => '无法检查更新，请检查网络后再试。';

  @override
  String updateAvailable(String version) {
    return '新版本 $version';
  }

  @override
  String get advancedUpdates => '更新';

  @override
  String get autoUpdateCheck => '自动检查更新';

  @override
  String get autoUpdateCheckOn => '有新版本时会提示。';

  @override
  String get autoUpdateCheckOff => '有重要更新时仍会提示，也可在“设置 > 关于”中检查。';

  @override
  String updateBannerImportant(String version) {
    return '重要更新：FerryBeam $version 已发布。';
  }

  @override
  String updateBannerRequired(String version) {
    return '需要更新到 FerryBeam $version 才能继续发送。';
  }

  @override
  String get updateRequiredNotice => '当前版本的 FerryBeam 已不能发送，更新后即可继续发送。';

  @override
  String get updateNotes => '更新内容';

  @override
  String updateNotesTitle(String version) {
    return '$version 更新内容';
  }
}
