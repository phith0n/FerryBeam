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
  String get select => '选择';

  @override
  String selectedCount(int count) {
    return '已选择 $count 条';
  }

  @override
  String get forward => '转发';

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
  String originalSize(String size) {
    return '原图 $size';
  }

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
  String sentMessages(int count) {
    return '已发送 $count 条消息';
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
  String picturesForward(int count) {
    return '转发这 $count 张图片';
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
  String get conversationPin => '置顶';

  @override
  String get conversationUnpin => '取消置顶';

  @override
  String get conversationPinned => '已置顶';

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
  String get deleteHereTitle => '从此设备删除？';

  @override
  String get deleteHereBody => 'FerryBeam 中的文件会一并删除，其他设备上已有的不受影响。';

  @override
  String get deleteEverywhere => '从所有设备删除';

  @override
  String get deleteEverywhereTitle => '从所有设备删除？';

  @override
  String get deleteEverywhereBody => 'FerryBeam 中的文件会一并删除，尚未收到的设备不会再收到。';

  @override
  String picturesDeleteTitle(int count) {
    return '从此设备删除这 $count 张图片？';
  }

  @override
  String get picturesDeleteBody => 'FerryBeam 中的相应文件会一并删除，其他设备上已有的不受影响。';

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
      'FerryBeam 中的相应文件会一并删除，尚未收到的设备不会再收到。';

  @override
  String messagesDeleteTitle(int count) {
    return '从此设备删除 $count 条消息？';
  }

  @override
  String messagesDeleteEverywhereTitle(int count) {
    return '从所有设备删除 $count 条消息？';
  }

  @override
  String get targetTitle => '发送给哪台设备？';

  @override
  String targetOne(String device) {
    return '发送给“$device”？';
  }

  @override
  String targetDeviceCount(int count) {
    return '$count 台设备';
  }

  @override
  String targetFiles(int count, String size) {
    return '$count 个文件 · $size';
  }

  @override
  String targetMessages(int count) {
    return '$count 条消息';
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

  @override
  String get plusCardBody => '传输更快，文件更大';

  @override
  String get plusOn => 'Plus 已开启';

  @override
  String plusActiveUntil(String date) {
    return '有效期至 $date';
  }

  @override
  String get plusHeadline => '传得更快，传得更大';

  @override
  String get plusTagline => '设备不在同一网络，传输也流畅';

  @override
  String get plusFaster => '跨网络传输更快';

  @override
  String get plusFasterBody => '设备不在同一 Wi-Fi 时，文件更快送达。';

  @override
  String get plusLarger => '支持更大的文件';

  @override
  String get plusLargerBody => '设备不在同一网络时，也能发送更大的文件。';

  @override
  String get plusDevices => '所有设备都能用';

  @override
  String get plusDevicesBody => '开启一次，你添加的所有设备自动生效。';

  @override
  String get plusFreeNote => '在同一 Wi-Fi 下，FerryBeam 本来就是全速，而且免费。';

  @override
  String get plusHaveCode => '我有激活码';

  @override
  String plusFilesUpTo(String size) {
    return '文件最大 $size';
  }

  @override
  String get plusOnDevices => '所有设备都能用';

  @override
  String get plusAnotherCode => '输入新的激活码';

  @override
  String get plusCode => '激活码';

  @override
  String get plusAddCode => '新的激活码可延长有效期。';

  @override
  String get plusTurnOn => '开启 Plus';

  @override
  String get plusExtend => '延长 Plus';

  @override
  String get plusCodeInvalid => '激活码无效。可能输入有误、已过期或已被使用。';

  @override
  String get plusCodeFailed => '暂时无法验证激活码。请检查网络，稍后重试。';

  @override
  String get plusActivated => '你的其他设备会自动生效。';
}

/// The translations for Chinese, using the Han script (`zh_Hant`).
class L10nZhHant extends L10nZh {
  L10nZhHant() : super('zh_Hant');

  @override
  String get navDevices => '裝置';

  @override
  String get navSettings => '設定';

  @override
  String lastSeen(String ago) {
    return '上次上線：$ago';
  }

  @override
  String get today => '今天';

  @override
  String get yesterday => '昨天';

  @override
  String get agoJustNow => '剛剛';

  @override
  String agoMinutes(int n) {
    return '$n 分鐘前';
  }

  @override
  String agoHours(int n) {
    return '$n 小時前';
  }

  @override
  String agoDays(int n) {
    return '$n 天前';
  }

  @override
  String remainingSeconds(int n) {
    return '剩餘 $n 秒';
  }

  @override
  String remainingMinutes(int n) {
    return '剩餘 $n 分鐘';
  }

  @override
  String remainingHours(int n) {
    return '剩餘 $n 小時';
  }

  @override
  String get thisDevice => '此裝置';

  @override
  String get removedDevice => '已移除的裝置';

  @override
  String otherDevices(int count) {
    String _temp0 = intl.Intl.pluralLogic(
      count,
      locale: localeName,
      other: '其他裝置（$count）',
      zero: '其他裝置',
    );
    return '$_temp0';
  }

  @override
  String get cancel => '取消';

  @override
  String get close => '關閉';

  @override
  String get save => '儲存';

  @override
  String get change => '變更';

  @override
  String get copy => '複製';

  @override
  String get select => '選取';

  @override
  String selectedCount(int count) {
    return '已選取 $count 則';
  }

  @override
  String get forward => '轉傳';

  @override
  String get copied => '已複製';

  @override
  String get delete => '刪除';

  @override
  String get startFailed => 'FerryBeam 無法啟動。';

  @override
  String uploadCount(int count) {
    return '正在傳送 $count 個檔案';
  }

  @override
  String preparingSend(int done, int total, int percent) {
    return '正在準備傳送：第 $done 個，共 $total 個 · $percent%';
  }

  @override
  String preparingSendOne(int percent) {
    return '正在準備傳送 · $percent%';
  }

  @override
  String get preparingTitle => '正在準備傳送';

  @override
  String get startFailedStorage => '此裝置上儲存的資料已損毀，或目前版本無法讀取，因此無法開啟。';

  @override
  String get startFailedKeychain =>
      'FerryBeam 無法從此 Mac 的鑰匙圈中讀取用於保護裝置身分的金鑰。請確認已登入並解鎖此 Mac，然後重新開啟 FerryBeam。';

  @override
  String get startFailedIdentityKey =>
      '此裝置的身分資訊與此 Mac 鑰匙圈中儲存的金鑰不符，FerryBeam 無法開啟。重設此 Mac 的鑰匙圈後可能出現這種情況。你可以將此 Mac 作為新裝置重新開始。';

  @override
  String get startFailedKeychainPhone =>
      'FerryBeam 無法從此 iPhone 的鑰匙圈中讀取用於保護裝置身分的金鑰。如果 iPhone 剛重新啟動，請先解鎖一次，然後重新開啟 FerryBeam。';

  @override
  String get startFailedIdentityKeyPhone =>
      '此裝置的身分資訊與此 iPhone 鑰匙圈中儲存的金鑰不符，FerryBeam 無法開啟。更換 iPhone 或從備份回復後可能出現這種情況。你可以將此 iPhone 作為新裝置重新開始。';

  @override
  String get resetData => '清除此裝置的資料並重新開始';

  @override
  String get resetDataTitle => '清除此裝置的資料？';

  @override
  String get resetDataBody =>
      'FerryBeam 在此裝置上儲存的紀錄、設定和接收的檔案都將被刪除，且無法復原。已儲存到其他位置的檔案不受影響。之後需要與其他裝置重新配對。';

  @override
  String get resetAsNewDevice => '清除此裝置的資料，作為新裝置重新開始';

  @override
  String get resetAsNewDevicePhone => '清除此裝置的資料，作為新裝置重新開始';

  @override
  String get resetAsNewDeviceTitle => '作為新裝置重新開始？';

  @override
  String get resetAsNewDeviceBody =>
      'FerryBeam 在此裝置上儲存的紀錄、設定和接收的檔案都將被刪除，且無法復原。已儲存到其他位置的檔案不受影響。之後需要與其他裝置重新配對。建議先在另一台裝置的裝置清單中移除此裝置。';

  @override
  String get resetAsNewDeviceConfirm => '清除並重新開始';

  @override
  String get resetDevice => '重設此裝置';

  @override
  String get resetDeviceTitle => '重設此裝置？';

  @override
  String get resetDeviceBody =>
      '此裝置將離開你的其他裝置，FerryBeam 在此裝置上儲存的紀錄、設定和接收的檔案都將被刪除，且無法復原。已儲存到其他位置的檔案不受影響。之後如需在此使用 FerryBeam，需要重新配對。';

  @override
  String get resetDeviceConfirm => '重設';

  @override
  String get clear => '清除';

  @override
  String get relayOfficial => 'FerryBeam 官方中繼';

  @override
  String get relayIroh => 'iroh 公用中繼';

  @override
  String get relayIrohBody =>
      '由 FerryBeam 所用網路元件 iroh 的開發者免費提供。有速度限制，不保證持續可用，適合試用。';

  @override
  String get relayCustom => '自訂中繼';

  @override
  String get relayCustomBody => '使用你自己部署的中繼伺服器。';

  @override
  String get relayCustomUse => '使用此位址';

  @override
  String get relayCustomTest => '測試連線';

  @override
  String get relayUrlEmpty => '請輸入中繼伺服器的位址。';

  @override
  String get relayUrlNotHttps =>
      '位址須以 https:// 開頭，例如 https://relay.example.com';

  @override
  String get relayUrlInvalid => '網址無效。';

  @override
  String get relayUrlHasQuery => '請刪除位址中 ? 或 # 及其後的內容。';

  @override
  String get relayTesting => '正在測試…';

  @override
  String relayTestOk(int ms) {
    return '連線正常，回應時間 $ms 毫秒。';
  }

  @override
  String get relayTestNotFound => '找不到此網域名稱。';

  @override
  String get relayTestTimeout => '6 秒內未收到回應。';

  @override
  String get relayTestCertificate => '憑證無效，無法建立安全連線。';

  @override
  String relayTestStatus(int status) {
    return '伺服器已回應（$status），但似乎不是中繼伺服器。';
  }

  @override
  String get relayTestUnreachable => '無法連線到此伺服器。';

  @override
  String get relaySwitchNote => '切換後，所有連線將中斷幾秒，隨後自動重新連線。';

  @override
  String get relaySwitchTitle => '立即切換中繼伺服器？';

  @override
  String get relaySwitchBusy => '有檔案正在傳輸。切換時連線將中斷幾秒，傳輸會暫停，並在重新連線後從中斷處繼續。';

  @override
  String get relaySwitchConfirm => '切換';

  @override
  String get errInsufficientSpace => '磁碟空間不足。請釋出空間後選擇「重試」，傳輸將從中斷處繼續。';

  @override
  String get errTooLarge => '此檔案超過 64 GiB 的單一檔案大小上限，無法傳輸。';

  @override
  String get fileHashMismatch => '接收的內容與原檔案不一致，已捨棄。可以重試。';

  @override
  String get changeSetting => '變更設定';

  @override
  String get connectionCustom => '自訂';

  @override
  String get advancedSettings => '進階設定';

  @override
  String get advancedServer => '連線伺服器';

  @override
  String get advancedServerIntro =>
      '兩台裝置不在同一網路時，透過此伺服器（中繼）找到對方並傳輸資料。伺服器僅轉送加密後的資料，無法查看內容。';

  @override
  String get relayOfficialBody => '由 FerryBeam 營運，有速度限制，僅轉送加密後的資料。';

  @override
  String get serverLanOnly => '不連線，僅區域網路';

  @override
  String get serverLanOnlyBody =>
      '不連線到任何伺服器，僅可與同一 Wi-Fi 或區域網路中的裝置，以及附近已開啟藍牙的裝置互傳。';

  @override
  String get diagTitle => '連線診斷';

  @override
  String get diagEntryHint => '中繼狀態、與各裝置之間的連線路徑，以及網路日誌。';

  @override
  String get diagStatus => '目前狀態';

  @override
  String get diagRelaySetting => '中繼設定';

  @override
  String get diagRelayUrl => '中繼位址';

  @override
  String get diagRelayConnection => '中繼連線';

  @override
  String get diagConnected => '已連線';

  @override
  String get diagNotConnected => '未連線';

  @override
  String get diagDevices => '裝置';

  @override
  String get diagNoDevices => '尚無其他裝置';

  @override
  String get diagPeerOffline => '離線';

  @override
  String get diagPeerDirect => '直接連線';

  @override
  String get diagPeerRelay => '中繼';

  @override
  String get diagPeerBluetooth => '藍牙';

  @override
  String get diagLog => '日誌（最新在前）';

  @override
  String get diagCopyLog => '複製日誌';

  @override
  String get diagLogEmpty => '尚無日誌。';

  @override
  String get routeDirect => '已連線';

  @override
  String get routeRelay => '已連線，速度較慢';

  @override
  String get routeBluetooth => '已連線，速度較慢';

  @override
  String get routeOffline => '未連線';

  @override
  String get routeDirectDetail => '兩台裝置已直接連線，全速傳輸。';

  @override
  String get routeRelayDetail => '透過伺服器連線，速度較慢。連上同一個 Wi-Fi 後更快。';

  @override
  String get routeBluetoothDetail => '透過藍牙連線，速度較慢。連上同一個 Wi-Fi 後更快。';

  @override
  String get routeOfflineDetail =>
      '無法連線。請確認該裝置已開啟 FerryBeam 並已連上網路，或在附近且已開啟藍牙。';

  @override
  String get routeRelayDetailWeb => '透過伺服器連線。網頁瀏覽器始終這樣連線，傳輸檔案比應用程式之間慢。';

  @override
  String get routeOfflineDetailWeb =>
      '無法連線。只有在該瀏覽器中開啟 FerryBeam 網頁並已連上網路時才能連線。';

  @override
  String get useRelay => '立即傳輸（較慢）';

  @override
  String fileSlowQuestion(String eta) {
    return '檔案較大，目前連線較慢，預計需要 $eta。有更快的連線後將自動傳輸。';
  }

  @override
  String get fileWaitingFaster => '正在等待更快的連線，連上後將自動繼續。';

  @override
  String get fileWaitingFasterSetting => '正在等待直接連線。依目前設定，檔案僅在兩台裝置直接連線時傳輸。';

  @override
  String get fileTooLargeForSlowLine =>
      '此檔案過大，無法透過目前連線傳輸。將兩台裝置連上同一個 Wi-Fi 後，傳輸將自動開始。';

  @override
  String fileSlowEta(String eta) {
    return '目前連線較慢，預計還需 $eta。連上同一個 Wi-Fi 可加快速度。';
  }

  @override
  String get fileSlowLong => '目前連線較慢，可能需要較長時間。連上同一個 Wi-Fi 可加快速度。';

  @override
  String fileSlowEtaWeb(String eta) {
    return '對方是網頁瀏覽器，傳輸較慢，預計還需 $eta。';
  }

  @override
  String get fileSlowLongWeb => '對方是網頁瀏覽器，傳輸較慢，可能需要較長時間。';

  @override
  String fileSlowQuestionWeb(String eta) {
    return '檔案較大，且來自網頁瀏覽器，傳輸較慢，預計需要 $eta。選擇「立即傳輸（較慢）」後才會傳輸。';
  }

  @override
  String get fileWaitingWeb => '對方是網頁瀏覽器，傳輸始終較慢。選擇「立即傳輸（較慢）」後才會傳輸。';

  @override
  String get fileTooLargeWeb => '此檔案過大，無法與網頁版互傳。請在那台裝置上改用 FerryBeam 應用程式傳送。';

  @override
  String get fileDirectOnlyWeb => '無法接收此檔案。依目前設定，檔案僅在直接連線時傳輸，而網頁瀏覽器無法直接連線。';

  @override
  String get etaUnderMinute => '不到 1 分鐘';

  @override
  String etaMinutes(int n) {
    return '$n 分鐘';
  }

  @override
  String etaHours(int n) {
    return '$n 小時';
  }

  @override
  String get etaLong => '較長時間';

  @override
  String get pairCopyTicket => '複製配對碼';

  @override
  String get pairHowTo => '在兩台裝置上開啟「新增裝置」，用一台掃描另一台的 QR 碼，或貼上其配對碼。';

  @override
  String get pairCodeHidden => '配對碼，已隱藏一部分';

  @override
  String get pairAdd => '新增';

  @override
  String get pairAdding => '正在新增';

  @override
  String pairAdded(String device) {
    return '已新增「$device」';
  }

  @override
  String get pairTicketCopied => '配對碼已複製';

  @override
  String get pairTicketFailed => '無法產生配對碼。請重試。';

  @override
  String get pairOrPaste => '貼上另一台裝置的配對碼';

  @override
  String get pairInvalidTicket => '這不是 FerryBeam 配對碼。請在另一台裝置上重新複製。';

  @override
  String get pairJoinFailed =>
      '無法連線到另一台裝置。請確認該裝置仍停留在「新增裝置」頁面，並將兩台裝置連上同一個 Wi-Fi，或靠近並開啟藍牙。';

  @override
  String get pairJoinFailedBluetooth =>
      '這台裝置沒有連上網路，只能用藍牙尋找另一台裝置，但沒有找到。請讓兩台裝置靠近，確認兩邊都開啟了藍牙，並讓另一台裝置停留在「新增裝置」頁面。';

  @override
  String get pairRequestBody => '僅當你剛剛在該裝置上貼上了此裝置的配對碼時，才選擇「允許」。';

  @override
  String get scanNoPermission => '掃描 QR 碼需要使用相機。請在系統設定中允許存取，或改為貼上配對碼。';

  @override
  String get scanUnavailable => '相機無法使用。請改為貼上配對碼。';

  @override
  String get errDetails => '詳細資訊';

  @override
  String get errGeneric => '發生問題，操作未完成。請稍後重試。';

  @override
  String get errInvalidArgument => '操作未完成：部分內容不符合要求。請檢查後重試。';

  @override
  String get errTicketExpired => '配對碼已過期。請重新掃描或複製。';

  @override
  String get errTicketRefused => '配對碼無效，可能已使用或已失效。請重新掃描或複製。';

  @override
  String get errPairingRejected => '另一台裝置拒絕了加入要求。';

  @override
  String get errPairingTimeout => '另一台裝置未回應。請在該裝置上選擇「允許」，然後重試。';

  @override
  String get errPairingInterrupted =>
      '和另一台裝置的連線中斷了，配對沒有完成。請讓另一台裝置停留在「新增裝置」頁面，再試一次。';

  @override
  String get errPairingInterruptedBluetooth =>
      '和另一台裝置的藍牙連線中斷了，配對沒有完成。請讓兩台裝置靠近一些，再試一次。';

  @override
  String get errPairingBusy => '還有一次新增裝置在進行中，請等幾秒再試。';

  @override
  String get errNotMember => '該裝置已不在你的裝置清單中。';

  @override
  String get errNotFound => '找不到此內容，可能已被刪除。';

  @override
  String get errInvalidState => '目前無法執行此操作。請稍後重試。';

  @override
  String get errAlreadyRunning => 'FerryBeam 已在執行中。請先關閉另一個 FerryBeam。';

  @override
  String get errTooLargeGeneric => '內容過大，無法傳送。';

  @override
  String get errSourceGone => '原檔案已被移動或刪除，無法傳輸。';

  @override
  String get errIdentity => '無法讀取此裝置的身分資訊。';

  @override
  String get errKeychainUnavailable => '無法從鑰匙圈中讀取用於保護此裝置身分的金鑰。';

  @override
  String get errIdentityKeyMismatch => '此裝置的身分資訊與鑰匙圈中儲存的金鑰不符。';

  @override
  String get errStorage => '無法讀取此裝置上儲存的資料。';

  @override
  String get errIo => '讀寫檔案時發生錯誤。請確認儲存空間充足，且儲存位置可寫入。';

  @override
  String get errNetwork => '網路連線發生問題。請檢查網路後重試。';

  @override
  String get errProtocol =>
      '無法識別另一台裝置傳來的資料，兩台裝置的 FerryBeam 版本可能不同。請將兩台裝置都更新到最新版本。';

  @override
  String get errCrypto => '收到的一項內容無法通過驗證，已忽略。';

  @override
  String get errUnsupported => '此功能暫時無法使用。';

  @override
  String get errShutdown => 'FerryBeam 正在關閉。';

  @override
  String get errNoSource => '目前沒有裝置可以提供此檔案。傳送此檔案的裝置上線後將自動繼續。';

  @override
  String get errMailboxFull => '有一台裝置長時間未上線，暫時無法為其儲存更多內容。該裝置上線後將自動同步，無需任何操作。';

  @override
  String get errMailboxForbidden =>
      '有一台裝置暫時無法接收新內容。該裝置與此裝置連線後將自動同步；如果該裝置已被移除，可忽略此提示。';

  @override
  String get removedBanner => '此裝置已不再與你的其他裝置配對，已有的內容仍然保留。重新加入即可繼續使用。';

  @override
  String get gotIt => '好';

  @override
  String removing(String device) {
    return '正在移除「$device」…';
  }

  @override
  String removedDone(String device) {
    return '已移除「$device」';
  }

  @override
  String get pairNoNetwork => '未連上網路，且無法使用藍牙。請連上網路，或在系統設定中允許 FerryBeam 使用藍牙。';

  @override
  String get pairInviteNoNetwork =>
      '未連上網路，且無法使用藍牙，其他裝置無法連線到此裝置。請連上網路，或在系統設定中允許 FerryBeam 使用藍牙。';

  @override
  String get errRemoved => '此裝置已不再與你的其他裝置配對。重新加入即可繼續使用。';

  @override
  String get errRemoveFailed => '無法移除該裝置。請稍後重試。';

  @override
  String get retry => '重試';

  @override
  String get view => '查看';

  @override
  String get moreActions => '更多';

  @override
  String get attachFiles => '加入檔案';

  @override
  String get pickPhotos => '照片';

  @override
  String get pickFiles => '檔案';

  @override
  String get photosAsOriginals => '照片以原圖傳送';

  @override
  String get photosAsOriginalsHint => '不轉換格式，不縮小';

  @override
  String originalSize(String size) {
    return '原圖 $size';
  }

  @override
  String get send => '傳送';

  @override
  String get removeAttachment => '移除';

  @override
  String get sentText => '已傳送';

  @override
  String sentFiles(int count) {
    return '已傳送 $count 個檔案';
  }

  @override
  String sentMessages(int count) {
    return '已傳送 $count 則訊息';
  }

  @override
  String get dropToSend => '放開即傳送';

  @override
  String get dropToAdd => '放開以加入檔案';

  @override
  String get loadingOlder => '正在載入更早的內容';

  @override
  String get addDevice => '新增裝置';

  @override
  String get emptyAloneTitle => '新增第二台裝置';

  @override
  String get emptyAloneBody => 'FerryBeam 用於在你自己的裝置之間傳輸文字和檔案，至少需要兩台裝置。';

  @override
  String get download => '下載';

  @override
  String get resume => '繼續下載';

  @override
  String filePartial(String progress) {
    return '已下載 $progress';
  }

  @override
  String fileWaitingFor(String device) {
    return '等待「$device」上線';
  }

  @override
  String fileSaved(String size) {
    return '$size，已收到';
  }

  @override
  String fileSentFromHere(String size) {
    return '$size，從此裝置送出';
  }

  @override
  String fileSourceGone(String device) {
    return '原檔案在「$device」上已被移動或刪除';
  }

  @override
  String get fileFailed => '下載已中斷';

  @override
  String get devicesEmpty => '目前只有此裝置。';

  @override
  String get devicesFootnote => '訊息僅傳送到你選擇的裝置，不會傳到其他位置。';

  @override
  String get deviceId => '裝置 ID';

  @override
  String get rename => '重新命名';

  @override
  String get renameTitle => '重新命名此裝置';

  @override
  String get renameHint => '例如：書房桌上型電腦';

  @override
  String get remove => '移除';

  @override
  String removeTitle(String device) {
    return '移除「$device」？';
  }

  @override
  String get removeBody =>
      '該裝置將不再接收新內容，也無法再與你的其他裝置同步。該裝置上已儲存的內容不會被刪除。在極少數情況下，此裝置之後可能需要重新配對。';

  @override
  String get pairScan => '掃描 QR 碼';

  @override
  String pairRequestTitle(String device) {
    return '「$device」要求加入';
  }

  @override
  String get pairAccept => '允許';

  @override
  String get pairReject => '拒絕';

  @override
  String get scanHint => '將相機對準另一台裝置上顯示的 QR 碼';

  @override
  String get settingsAutoDownload => '自動下載';

  @override
  String get settingsAutoDownloadHint => '超過此大小的檔案，需選擇「下載」後才開始下載。';

  @override
  String get settingsAutoDownloadHintAll => '所有檔案收到後自動下載。';

  @override
  String get settingsAutoDownloadHintNever => '檔案需選擇「下載」後才開始下載。';

  @override
  String get autoDownloadNever => '不自動下載';

  @override
  String get autoDownloadAlways => '不限大小';

  @override
  String autoDownloadUpTo(String size) {
    return '不超過 $size';
  }

  @override
  String get settingsServerUrl => '信箱與推播伺服器';

  @override
  String get settingsServerUrlHint =>
      '輸入自行架設的 ferrybeam-server 的位址。留空則使用預設伺服器。';

  @override
  String get settingsDefault => '預設';

  @override
  String get settingsUseDefault => '還原預設值';

  @override
  String get settingsUrlInvalid => '請輸入以 https:// 開頭的位址';

  @override
  String get settingsAutostart => '開機時啟動';

  @override
  String get settingsAutostartHint => '啟動後常駐在系統匣中，無需開啟視窗即可接收。';

  @override
  String get settingsAboutSection => '關於';

  @override
  String settingsVersion(String version) {
    return '版本 $version';
  }

  @override
  String get settingsLicenses => '開放原始碼授權';

  @override
  String get trayShow => '開啟 FerryBeam';

  @override
  String get trayQuit => '結束';

  @override
  String notifyItems(int count) {
    return '$count 則新訊息';
  }

  @override
  String get notifySaved => '檔案已儲存';

  @override
  String transferCount(int count) {
    return '$count 個檔案';
  }

  @override
  String get transferWaiting => '等待連線';

  @override
  String get fileSaveAs => '另存新檔…';

  @override
  String get fileSave => '儲存';

  @override
  String get fileOpenWith => '用其他應用程式開啟';

  @override
  String get fileOpenFailed => '無法開啟此檔案。';

  @override
  String get fileNoAppTitle => '此裝置無法開啟此檔案';

  @override
  String get fileNoAppBody => '此裝置上沒有可顯示此類檔案的應用程式。你可以嘗試用其他應用程式開啟，或儲存該檔案。';

  @override
  String get fileProgramTitle => '此檔案可能是程式';

  @override
  String get fileProgramBody =>
      '開啟此檔案會在電腦上執行程式，因此 FerryBeam 不會代為開啟。如果確定檔案安全，可在資料夾中找到它並自行開啟。Windows 可能會再次提示確認。';

  @override
  String get fileProgramBodyLinux =>
      '開啟此檔案會在電腦上執行程式，因此 FerryBeam 不會代為開啟。如果確定檔案安全，可在資料夾中找到它並自行開啟。';

  @override
  String get fileSavedDone => '已儲存';

  @override
  String get fileSavedToPhotos => '已儲存到「照片」';

  @override
  String get fileSaveFailed => '無法儲存此檔案。';

  @override
  String exportFreeSpace(String size) {
    return '已儲存。是否從 FerryBeam 中刪除此檔案，以釋出 $size 空間？';
  }

  @override
  String get keepInFerryBeam => '保留';

  @override
  String get deleteFromFerryBeam => '從 FerryBeam 刪除';

  @override
  String get fileRemovedLocal => '已從 FerryBeam 刪除';

  @override
  String get fileRemoveFailed => '無法刪除此檔案。請稍後重試。';

  @override
  String imageCounter(int index, int count) {
    return '第 $index 張，共 $count 張';
  }

  @override
  String get imagePrevious => '上一張';

  @override
  String get imageNext => '下一張';

  @override
  String get imageUnreadable => '無法在此處顯示此圖片。';

  @override
  String get imageOpenInSystem => '在系統中查看';

  @override
  String get share => '分享';

  @override
  String get saveToPhotos => '儲存到「照片」';

  @override
  String get imageCopy => '複製圖片';

  @override
  String get imageCopied => '已複製圖片';

  @override
  String get imageCopyFailed => '無法複製此圖片。';

  @override
  String get settingsStorageSection => '儲存空間';

  @override
  String storageUsed(String size) {
    return 'FerryBeam 已佔用 $size';
  }

  @override
  String get storageUnknown => '暫時無法取得 FerryBeam 佔用的空間。';

  @override
  String storageFileCount(int count) {
    String _temp0 = intl.Intl.pluralLogic(
      count,
      locale: localeName,
      other: '$count 個檔案',
    );
    return '$_temp0';
  }

  @override
  String storageDeviceFree(String size) {
    return '此裝置剩餘 $size';
  }

  @override
  String get storageExplain => '接收的檔案儲存在 FerryBeam 中。如需存放到其他位置，請在檔案上選擇「儲存」。';

  @override
  String get storageExplainDesktop =>
      '接收的檔案儲存在 FerryBeam 中。如需存放到其他位置，請在檔案上選擇「另存新檔」，或將檔案拖曳到桌面或資料夾中。';

  @override
  String get storageExplainSaveAs =>
      '接收的檔案儲存在 FerryBeam 中。如需存放到其他位置，請在檔案上選擇「另存新檔」。';

  @override
  String get storageClearOld => '清理 30 天前的檔案';

  @override
  String get storageClearSaved => '清理所有已儲存的檔案';

  @override
  String get storageClearOldTitle => '清理 30 天前的檔案？';

  @override
  String get storageClearOldBody =>
      '30 天前接收的檔案將從此裝置的 FerryBeam 中刪除。你另行儲存的副本不受影響。';

  @override
  String get storageClearSavedTitle => '清理所有已儲存的檔案？';

  @override
  String get storageClearSavedBody =>
      '已儲存到其他位置的檔案將從此裝置的 FerryBeam 中刪除。你儲存的副本不受影響。';

  @override
  String storageFrees(String size) {
    return '可釋出 $size。';
  }

  @override
  String get storageClear => '清理';

  @override
  String storageCleared(String size) {
    return '已釋出 $size';
  }

  @override
  String get storageNothing => '沒有需要清理的檔案。';

  @override
  String get storageClearFailed => '清理失敗。請稍後重試。';

  @override
  String storageReminder(String size) {
    return 'FerryBeam 已佔用 $size。可在「設定」中清理舊檔案。';
  }

  @override
  String get storageReminderLowDisk =>
      '此裝置的儲存空間即將用盡。可在「設定」中清理 FerryBeam 接收的檔案。';

  @override
  String get storageReminderAction => '前往清理';

  @override
  String get relayDownNotice => '無法連線到伺服器。目前僅可與同一 Wi-Fi 下的裝置，或附近已開啟藍牙的裝置互傳。';

  @override
  String get relayDownAction => '查看設定';

  @override
  String get showInFolder => '在資料夾中顯示';

  @override
  String get settingsAutostartMac => '登入時開啟';

  @override
  String get settingsAutostartHintMac => '啟動後常駐在選單列中，無需開啟視窗即可接收。';

  @override
  String get settingsAutostartLinux => '登入時啟動';

  @override
  String get settingsAutostartHintLinux => '啟動後在背景執行，無需開啟視窗即可接收。';

  @override
  String get menuSettings => '設定…';

  @override
  String get menuFile => '檔案';

  @override
  String get menuCloseWindow => '關閉視窗';

  @override
  String timelineOnline(int count) {
    return '$count 台裝置在線上';
  }

  @override
  String get timelineAllOffline => '其他裝置均不在線上';

  @override
  String get timelineNoDevices => '尚無其他裝置';

  @override
  String newEntries(int count) {
    String _temp0 = intl.Intl.pluralLogic(
      count,
      locale: localeName,
      other: '$count 則新訊息',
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
      other: '$count 張未下載',
    );
    return '$_temp0';
  }

  @override
  String picturesGone(int count) {
    String _temp0 = intl.Intl.pluralLogic(
      count,
      locale: localeName,
      other: '$count 張已無法查看',
    );
    return '$_temp0';
  }

  @override
  String picturesForward(int count) {
    return '轉傳這 $count 張圖片';
  }

  @override
  String picturesDelete(int count) {
    return '刪除這 $count 張圖片';
  }

  @override
  String get platformWindows => 'Windows 電腦';

  @override
  String get platformMac => 'Mac';

  @override
  String get platformLinux => 'Linux 電腦';

  @override
  String get platformAndroid => 'Android 手機或平板電腦';

  @override
  String get platformIphone => 'iPhone 或 iPad';

  @override
  String get platformCli => '命令列程式';

  @override
  String get platformWeb => '網頁瀏覽器';

  @override
  String get detailStatus => '連線狀態';

  @override
  String get detailLastSeen => '上次上線';

  @override
  String get removeDevice => '移除裝置';

  @override
  String get showAll => '顯示全部';

  @override
  String get fullText => '全文';

  @override
  String fileSendingTo(String device) {
    return '正在傳送給$device';
  }

  @override
  String get listSeparator => '、';

  @override
  String get done => '完成';

  @override
  String get navMessages => '訊息';

  @override
  String get allDevices => '所有裝置';

  @override
  String get allDevicesHint => '同時傳送給所有裝置';

  @override
  String get conversationNoMessages => '尚無訊息';

  @override
  String get conversationRemoved => '已移除';

  @override
  String get conversationPin => '置頂';

  @override
  String get conversationUnpin => '取消置頂';

  @override
  String get conversationPinned => '已置頂';

  @override
  String summaryFrom(String device, String text) {
    return '$device：$text';
  }

  @override
  String get summaryPicture => '圖片';

  @override
  String composerHintTo(String device) {
    return '傳送給「$device」';
  }

  @override
  String get composerHintAll => '傳送給所有裝置';

  @override
  String get composerAlone => '新增裝置後即可傳送';

  @override
  String composerReadOnly(String device) {
    return '「$device」已不在你的裝置中，無法再向其傳送內容。此處的內容仍可查看和刪除。';
  }

  @override
  String get deleteConversation => '刪除此對話';

  @override
  String deleteConversationTitle(String device) {
    return '刪除與「$device」的對話？';
  }

  @override
  String get deleteConversationBody =>
      '此對話中的所有訊息和收到的檔案都會從此裝置上刪除，且無法復原。已儲存到其他位置的檔案不受影響。';

  @override
  String get deleteConversationConfirm => '刪除';

  @override
  String get headerRemoved => '已不在你的裝置中';

  @override
  String get conversationEmptyTitle => '此處尚無訊息';

  @override
  String conversationEmptyDevice(String device) {
    return '在此處傳送的文字和檔案僅傳送給「$device」。';
  }

  @override
  String get conversationEmptyAll => '在此處傳送的文字和檔案將同時傳送給你的所有裝置。';

  @override
  String get deliveryWaiting => '等待對方上線';

  @override
  String get deliverySent => '已送出';

  @override
  String get deliveryDelivered => '已送達';

  @override
  String get deliveryExpired => '未送達';

  @override
  String get deliveryRefused => '傳送失敗';

  @override
  String get deliveryCancelled => '已取消';

  @override
  String deliveryCount(int done, int total) {
    return '已送達 $done/$total';
  }

  @override
  String deliveryCountFailed(int count) {
    return '$count 台未送達';
  }

  @override
  String get deliveryDetailsTitle => '送達情況';

  @override
  String get deleteHereTitle => '從此裝置刪除？';

  @override
  String get deleteHereBody => 'FerryBeam 中的檔案會一併刪除，其他裝置上已有的不受影響。';

  @override
  String get deleteEverywhere => '從所有裝置刪除';

  @override
  String get deleteEverywhereTitle => '從所有裝置刪除？';

  @override
  String get deleteEverywhereBody => 'FerryBeam 中的檔案會一併刪除，尚未收到的裝置不會再收到。';

  @override
  String picturesDeleteTitle(int count) {
    return '從此裝置刪除這 $count 張圖片？';
  }

  @override
  String get picturesDeleteBody => 'FerryBeam 中的相應檔案會一併刪除，其他裝置上已有的不受影響。';

  @override
  String picturesDeleteEverywhere(int count) {
    return '從所有裝置刪除這 $count 張圖片';
  }

  @override
  String picturesDeleteEverywhereTitle(int count) {
    return '從所有裝置刪除這 $count 張圖片？';
  }

  @override
  String get picturesDeleteEverywhereBody =>
      'FerryBeam 中的相應檔案會一併刪除，尚未收到的裝置不會再收到。';

  @override
  String messagesDeleteTitle(int count) {
    return '從此裝置刪除 $count 則訊息？';
  }

  @override
  String messagesDeleteEverywhereTitle(int count) {
    return '從所有裝置刪除 $count 則訊息？';
  }

  @override
  String get targetTitle => '傳送給哪台裝置？';

  @override
  String targetOne(String device) {
    return '傳送給「$device」？';
  }

  @override
  String targetDeviceCount(int count) {
    return '$count 台裝置';
  }

  @override
  String targetFiles(int count, String size) {
    return '$count 個檔案 · $size';
  }

  @override
  String targetMessages(int count) {
    return '$count 則訊息';
  }

  @override
  String dropToSendHintTo(String device) {
    return '再按傳送，傳給「$device」';
  }

  @override
  String get dropToSendHintAll => '再按傳送，傳給所有裝置';

  @override
  String dropToSendHintNow(String device) {
    return '檔案將傳送給「$device」';
  }

  @override
  String get dropToSendHintChoose => '放開後選擇接收裝置';

  @override
  String get noOtherDevice => '尚無其他裝置。請先新增裝置，然後傳送。';

  @override
  String get sendMessage => '傳送訊息';

  @override
  String unreadCount(int count) {
    return '$count 則未讀';
  }

  @override
  String fileSourcesLeft(String device) {
    return '「$device」已不在你的裝置中，無法再下載此檔案。';
  }

  @override
  String get settingsDeviceName => '裝置名稱';

  @override
  String get settingsFilesSection => '檔案';

  @override
  String get slowFilesTitle => '連線較慢時';

  @override
  String slowFilesAsk(String size) {
    return '超過 $size 時詢問';
  }

  @override
  String get slowFilesAlways => '不詢問';

  @override
  String get slowFilesWait => '一律等待';

  @override
  String get slowFilesAskHint => '較小的檔案立即傳輸；更大的檔案等待更快的連線，也可在檔案上選擇「立即傳輸（較慢）」。';

  @override
  String get slowFilesAlwaysHint => '所有檔案立即傳輸，只是速度較慢。';

  @override
  String get slowFilesWaitHint => '檔案等到連線變快再傳輸，例如連上同一個 Wi-Fi 時。文字不受影響。';

  @override
  String slowFilesCap(String cap) {
    return '超過 $cap 的檔案始終等待更快的連線。';
  }

  @override
  String get settingsMessagesSection => '訊息';

  @override
  String get settingsEnterSends => '按 Enter 傳送';

  @override
  String get settingsEnterSendsOn => 'Shift+Enter 換行。';

  @override
  String settingsEnterSendsOff(String keys) {
    return 'Enter 換行，$keys 傳送。';
  }

  @override
  String get settingsNotifyMessages => '新訊息通知';

  @override
  String get settingsNotifyMessagesOn => 'FerryBeam 視窗不在前景時顯示。';

  @override
  String get settingsNotifyMessagesOff => '新增裝置的要求仍會通知。';

  @override
  String get settingsNotificationContent => '通知中顯示內容';

  @override
  String get settingsNotificationContentOn => '通知顯示文字內容或檔案名稱。';

  @override
  String get settingsNotificationContentOff => '通知只顯示來自哪台裝置。';

  @override
  String get settingsAppearanceSection => '外觀';

  @override
  String get settingsTheme => '主題';

  @override
  String get settingsLanguage => '語言';

  @override
  String get followSystem => '跟隨系統';

  @override
  String get themeLight => '淺色';

  @override
  String get themeDark => '深色';

  @override
  String get advancedRestoreDefaults => '還原預設值';

  @override
  String get advancedMailboxIntro => '為暫時離線的裝置儲存加密訊息，並喚醒手機。它與連線伺服器是兩個不同的伺服器。';

  @override
  String get advancedMailboxAddress => '位址';

  @override
  String get renameDuplicate => '已有裝置使用這個名稱';

  @override
  String get notifyNewMessage => '新訊息';

  @override
  String updateBanner(String version) {
    return 'FerryBeam $version 已發布。';
  }

  @override
  String get updateInstall => '更新';

  @override
  String get updateLater => '稍後';

  @override
  String updateDownloading(int percent) {
    return '正在下載更新… $percent%';
  }

  @override
  String get updateInstalling => '正在安裝，FerryBeam 會自動重新開啟。';

  @override
  String get updateFailed => '更新沒有成功，請稍後再試。';

  @override
  String get updateCheck => '檢查更新';

  @override
  String get updateChecking => '正在檢查…';

  @override
  String get updateUpToDate => '已是最新版本。';

  @override
  String get updateCheckFailed => '無法檢查更新，請檢查網路後再試。';

  @override
  String updateAvailable(String version) {
    return '新版本 $version';
  }

  @override
  String get advancedUpdates => '更新';

  @override
  String get autoUpdateCheck => '自動檢查更新';

  @override
  String get autoUpdateCheckOn => '有新版本時會提示。';

  @override
  String get autoUpdateCheckOff => '有重要更新時仍會提示，也可在「設定 > 關於」中檢查。';

  @override
  String updateBannerImportant(String version) {
    return '重要更新：FerryBeam $version 已發布。';
  }

  @override
  String updateBannerRequired(String version) {
    return '需要更新到 FerryBeam $version 才能繼續傳送。';
  }

  @override
  String get updateRequiredNotice => '目前版本的 FerryBeam 已無法傳送，更新後即可繼續傳送。';

  @override
  String get updateNotes => '更新內容';

  @override
  String updateNotesTitle(String version) {
    return '$version 更新內容';
  }

  @override
  String get plusCardBody => '傳輸更快，檔案更大';

  @override
  String get plusOn => 'Plus 已開啟';

  @override
  String plusActiveUntil(String date) {
    return '有效期限至 $date';
  }

  @override
  String get plusHeadline => '傳得更快，傳得更大';

  @override
  String get plusTagline => '裝置不在同一網路，傳輸也流暢';

  @override
  String get plusFaster => '跨網路傳輸更快';

  @override
  String get plusFasterBody => '裝置不在同一個 Wi-Fi 時，檔案更快送達。';

  @override
  String get plusLarger => '支援更大的檔案';

  @override
  String get plusLargerBody => '裝置不在同一網路時，也能傳送更大的檔案。';

  @override
  String get plusDevices => '所有裝置都能用';

  @override
  String get plusDevicesBody => '開啟一次，你新增的所有裝置自動生效。';

  @override
  String get plusFreeNote => '在同一個 Wi-Fi 下，FerryBeam 本來就是全速，而且免費。';

  @override
  String get plusHaveCode => '我有啟用碼';

  @override
  String plusFilesUpTo(String size) {
    return '檔案最大 $size';
  }

  @override
  String get plusOnDevices => '所有裝置都能用';

  @override
  String get plusAnotherCode => '輸入新的啟用碼';

  @override
  String get plusCode => '啟用碼';

  @override
  String get plusAddCode => '新的啟用碼可延長有效期限。';

  @override
  String get plusTurnOn => '開啟 Plus';

  @override
  String get plusExtend => '延長 Plus';

  @override
  String get plusCodeInvalid => '啟用碼無效。可能輸入有誤、已過期或已被使用。';

  @override
  String get plusCodeFailed => '暫時無法驗證啟用碼。請檢查網路，稍後重試。';

  @override
  String get plusActivated => '你的其他裝置會自動生效。';
}
