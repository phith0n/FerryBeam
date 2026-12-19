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
  String get thisDevice => '这台设备';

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
  String get startFailedStorage => '这台设备上保存的数据当前版本无法读取，或者已经损坏，无法打开。';

  @override
  String get startFailedKeychain =>
      'FerryBeam 没能从这台 Mac 的钥匙串里取到保护设备身份的钥匙。请确认已经登录并解锁了这台 Mac，然后重新打开 FerryBeam。';

  @override
  String get startFailedIdentityKey =>
      '这台设备的身份信息和这台 Mac 钥匙串里保存的钥匙对不上，FerryBeam 打不开它。重置过这台 Mac 的钥匙串后可能会这样。你可以让这台 Mac 作为新设备重新开始。';

  @override
  String get startFailedKeychainPhone =>
      'FerryBeam 没能从这台 iPhone 的钥匙串里取到保护设备身份的钥匙。如果手机刚重启过，请先解锁一次，然后重新打开 FerryBeam。';

  @override
  String get startFailedIdentityKeyPhone =>
      '这台设备的身份信息和这台 iPhone 钥匙串里保存的钥匙对不上，FerryBeam 打不开它。换了新 iPhone 或从备份恢复后可能会这样。你可以让这台 iPhone 作为新设备重新开始。';

  @override
  String get resetData => '清除本机数据并重新开始';

  @override
  String get resetDataTitle => '清除这台设备的数据？';

  @override
  String get resetDataBody =>
      '这台设备上 FerryBeam 保存的记录、设置和收到的文件都会被删除，无法恢复。已经保存到其他地方的文件不受影响。之后需要和其他设备重新配对。';

  @override
  String get resetAsNewDevice => '清除本机数据，作为新设备重新开始';

  @override
  String get resetAsNewDevicePhone => '清除本机数据，作为新设备重新开始';

  @override
  String get resetAsNewDeviceTitle => '作为新设备重新开始？';

  @override
  String get resetAsNewDeviceBody =>
      '这台设备上 FerryBeam 保存的记录、设置和收到的文件都会被删除，无法恢复。已经保存到其他地方的文件不受影响。之后需要和其他设备重新配对。建议先在另一台设备的设备列表里移除这台设备。';

  @override
  String get resetAsNewDeviceConfirm => '清除并重新开始';

  @override
  String get clear => '清除';

  @override
  String get relayOfficial => 'FerryBeam 官方中转';

  @override
  String get relayIroh => 'iroh 公共中转';

  @override
  String get relayIrohBody =>
      '由 FerryBeam 所用的联网组件 iroh 的开发方免费提供，有限速，不保证一直可用，适合试用。';

  @override
  String get relayCustom => '自定义中转';

  @override
  String get relayCustomBody => '使用你自己部署的中转服务器。';

  @override
  String get relayCustomUse => '使用这个地址';

  @override
  String get relayCustomTest => '测试连接';

  @override
  String get relayUrlEmpty => '请填写你的中转服务器地址。';

  @override
  String get relayUrlNotHttps =>
      '地址要以 https:// 开头，例如 https://relay.example.com';

  @override
  String get relayUrlInvalid => '这不是有效的网址。';

  @override
  String get relayUrlHasQuery => '请去掉地址里 ? 或 # 及其后面的部分。';

  @override
  String get relayTesting => '正在测试…';

  @override
  String relayTestOk(int ms) {
    return '连接正常，$ms 毫秒内有响应。';
  }

  @override
  String get relayTestNotFound => '找不到这个域名。';

  @override
  String get relayTestTimeout => '等了 6 秒没有响应。';

  @override
  String get relayTestCertificate => '证书无效，无法建立安全连接。';

  @override
  String relayTestStatus(int status) {
    return '服务器有响应（$status），但不像是中转服务器。';
  }

  @override
  String get relayTestUnreachable => '连不上这台服务器。';

  @override
  String get relaySwitchNote => '切换后所有连接会断开几秒，然后自动重连。';

  @override
  String get relaySwitchTitle => '现在切换中转服务器？';

  @override
  String get relaySwitchBusy => '有文件正在传输。切换时连接会断开几秒，传输会暂停，重连后从中断的地方继续。';

  @override
  String get relaySwitchConfirm => '切换';

  @override
  String get errInsufficientSpace => '磁盘空间不足。腾出空间后点「重试」，会从中断的地方继续。';

  @override
  String get errTooLarge => '这个文件超过 64 GiB，超出了单个文件的上限，无法传输。';

  @override
  String get fileHashMismatch => '收到的内容和原文件对不上，已经丢弃，可以重试。';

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
      '两台设备不在同一个网络时，经这台服务器（中转）互相找到并传输数据。它只转发加密后的数据，看不到内容。';

  @override
  String get relayOfficialBody => '由 FerryBeam 运营，有限速，只转发加密后的数据。';

  @override
  String get serverLanOnly => '不连接，仅局域网';

  @override
  String get serverLanOnlyBody => '不连接任何服务器，只能和同一个 Wi-Fi 或局域网里的设备互传。';

  @override
  String get advancedSlowLine => '文件经慢速线路（中转）传输';

  @override
  String get slowLineIntro => '两台设备不能直接连接时，数据要绕经中转服务器，速度慢得多。文字消息很小，总是可以这样传。';

  @override
  String get slowAuto => '自动';

  @override
  String slowAutoBody(String limit) {
    return '不超过 $limit 的文件自动经中转传；更大的文件等到有更快的线路时再传。用你自己的中转服务器时不限大小。';
  }

  @override
  String get slowAsk => '每次先问我';

  @override
  String slowAskBody(String size) {
    return '超过 $size 的文件经中转传之前先问你，由你决定。';
  }

  @override
  String get slowDirectOnly => '不允许，只在直连时传';

  @override
  String get slowDirectOnlyBody => '文件等到两台设备能直接连接时再传，例如在同一个 Wi-Fi 下。';

  @override
  String get slowLanOnly => '选了「不连接，仅局域网」时不使用。';

  @override
  String get diagTitle => '连接诊断';

  @override
  String get diagEntryHint => '中转、和每台设备之间的连接路径，以及网络日志。';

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
  String get diagNoDevices => '还没有其他设备';

  @override
  String get diagPeerOffline => '离线';

  @override
  String get diagPeerDirect => '直连';

  @override
  String get diagPeerRelay => '中转';

  @override
  String get diagLog => '日志（最新的在上面）';

  @override
  String get diagCopyLog => '复制日志';

  @override
  String get diagLogEmpty => '还没有日志。';

  @override
  String get routeDirect => '已连接';

  @override
  String get routeRelay => '已连接，速度较慢';

  @override
  String get routeOffline => '未连接';

  @override
  String get routeDirectDetail => '连接良好，全速传输。';

  @override
  String get routeRelayDetail => '能传，但比较慢。两台设备连到同一个 Wi-Fi 会快很多。';

  @override
  String get routeOfflineDetail => '现在连不上。确认那台设备开着 FerryBeam 并且联网。';

  @override
  String get useRelay => '现在就传（较慢）';

  @override
  String get waitForDirect => '等更快的线路';

  @override
  String fileSlowQuestion(String device, String size, String eta) {
    return '「$device」现在只能通过较慢的线路连接。这个文件有 $size，预计要 $eta。现在就传吗？';
  }

  @override
  String get fileWaitingFaster => '正在等待更快的线路，连上后自动继续。';

  @override
  String get fileWaitingFasterSetting =>
      '正在等待更快的线路。按你的设置，文件只在两台设备能直接连接时传，例如在同一个 Wi-Fi 下。';

  @override
  String get fileTooLargeForSlowLine =>
      '这个文件太大，当前线路传不了。把两台设备连到同一个 Wi-Fi 就能传，到时会自动开始。';

  @override
  String fileSlowEta(String eta) {
    return '当前线路较慢，预计还需 $eta。把两台设备连到同一个 Wi-Fi 会快很多。';
  }

  @override
  String get fileSlowLong => '当前线路较慢，可能需要较长时间。把两台设备连到同一个 Wi-Fi 会快很多。';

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
  String notifyRelayBody(Object name, Object size) {
    return '$name（$size）现在只能通过较慢的线路传输。';
  }

  @override
  String get pairInviteBody =>
      '在另一台设备上打开 FerryBeam，点「加入另一台设备」，扫这个二维码；或者把下面的配对码复制过去。';

  @override
  String get pairCopyTicket => '复制配对码';

  @override
  String get pairTicketCopied => '配对码已复制';

  @override
  String get pairTicketFailed => '没能生成配对码，请重试。';

  @override
  String get pairNewCode => '换一个新的配对码';

  @override
  String get pairJoinBody => '这台设备会和另一台设备连在一起。这台设备上已有的内容会留在这台设备上。';

  @override
  String get pairOrPaste => '或者粘贴配对码';

  @override
  String get pairInvalidTicket => '这不是 FerryBeam 的配对码。请在另一台设备上重新复制。';

  @override
  String get pairJoinFailed =>
      '连不上另一台设备。请确认它开着 FerryBeam、二维码还显示在屏幕上；两台设备在同一个 Wi-Fi 下最容易成功。';

  @override
  String get pairRequestBody => '只有当你刚刚在那台设备上扫了码或粘贴了配对码时，才点「允许」。';

  @override
  String get scanNoPermission => '扫码需要用摄像头。请在系统设置里允许，或者改用粘贴配对码。';

  @override
  String get scanUnavailable => '摄像头不可用，请改用粘贴配对码。';

  @override
  String get errDetails => '详细信息';

  @override
  String get errGeneric => '出了点问题，没有完成。请稍后再试。';

  @override
  String get errInvalidArgument => '没有完成：有内容不符合要求，请检查后再试。';

  @override
  String get errTicketExpired => '这个配对码已经过期。请在另一台设备上换一个新的。';

  @override
  String get errTicketRefused => '另一台设备不接受这个配对码，它可能已经用过了。请换一个新的配对码再试。';

  @override
  String get errPairingRejected => '另一台设备拒绝了这次加入。';

  @override
  String get errPairingTimeout => '另一台设备一直没有回应。请在它上面点「允许」，再试一次。';

  @override
  String get errPairingInterrupted => '配对没有完成，连接中途断了。请在另一台设备上换一个新的配对码再试。';

  @override
  String get errAlreadyPaired =>
      '这台设备已经和其他设备连在一起了，不能再扫别人的码加入。请反过来：在这台设备上点「添加设备」→「从这台设备邀请」显示配对码，用新设备扫它。';

  @override
  String get errNotMember => '那台设备已经不在你的设备列表里了。';

  @override
  String get errNotFound => '找不到这条内容，它可能已被删除。';

  @override
  String get errInvalidState => '现在不能这样做，请稍后再试。';

  @override
  String get errAlreadyRunning => 'FerryBeam 已经在运行了。请先关掉另一个 FerryBeam。';

  @override
  String get errTooLargeGeneric => '内容太大了，无法发送。';

  @override
  String get errSourceGone => '原文件已被移动或删除，没法传了。';

  @override
  String get errIdentity => '读不出这台设备的身份信息。';

  @override
  String get errKeychainUnavailable => '没能从钥匙串里取到保护这台设备身份的钥匙。';

  @override
  String get errIdentityKeyMismatch => '这台设备的身份信息和钥匙串里保存的钥匙对不上。';

  @override
  String get errStorage => '读不出这台设备上保存的数据。';

  @override
  String get errIo => '读写文件时出错。请确认空间足够，并且保存位置可以写入。';

  @override
  String get errNetwork => '网络出了问题。请检查网络连接后再试。';

  @override
  String get errProtocol => '另一台设备发来的数据看不懂，可能两边的 FerryBeam 版本不同。请把两台都更新到最新版。';

  @override
  String get errCrypto => '收到的一条内容无法验证，已忽略。';

  @override
  String get errUnsupported => '这个功能还不能用。';

  @override
  String get errShutdown => 'FerryBeam 正在关闭。';

  @override
  String get errNoSource => '暂时没有设备能提供这个文件。发送它的设备上线后会自动继续。';

  @override
  String get errMailboxFull => '有一台设备很久没上线，暂时存不下更多内容。它上线后会自动补齐，你不用做什么。';

  @override
  String get errMailboxForbidden =>
      '有一台设备暂时收不到新内容。它和这台设备连上后会自动补齐；如果它已被移除，可以忽略。';

  @override
  String get leavingBanner => '这台设备正在和你的其他设备断开。等它们知道后就会完成，这期间不能发送新内容。';

  @override
  String get composerLeaving => '正在断开，暂时不能发送。';

  @override
  String get removedBanner =>
      '这台设备已不再和你的其他设备连在一起。它上面已有的内容都还在。想继续用，就在另一台设备上把它重新添加进来。';

  @override
  String get notRecognizedBanner => '你的其他设备不再认识这台设备了。请把它重新添加一次：在另一台设备上点「添加设备」。';

  @override
  String forkedBanner(String device) {
    return '「$device」的记录和你的其他设备对不上。为了安全，建议把它移除，然后重新添加。';
  }

  @override
  String forkedRemove(String device) {
    return '移除「$device」';
  }

  @override
  String get gotIt => '知道了';

  @override
  String removing(String device) {
    return '正在移除「$device」…';
  }

  @override
  String removedDone(String device) {
    return '已移除「$device」';
  }

  @override
  String get pairJoinWaiting =>
      '正在连接另一台设备并等它确认，最多需要半分钟。请在那台设备上点「允许」；如果那台一直没有弹出确认，说明两台设备之间连不上，请让它们连同一个 Wi-Fi。';

  @override
  String get pairNoNetwork =>
      '这台设备没有连上任何网络（Wi-Fi 或移动数据），连不上另一台。请先打开网络：两台设备连同一个 Wi-Fi，或者都能上网。';

  @override
  String get pairInviteNoNetwork =>
      '这台设备没有连上任何网络，别的设备扫了这个码也连不上。请先打开 Wi-Fi 或移动数据，再换一个新的配对码。';

  @override
  String get errRemoved => '这台设备已不再和你的其他设备连在一起。它上面已有的内容都还在；想继续用，就把它重新添加进来。';

  @override
  String get errNotRecognized => '你的其他设备不再认识这台设备了，请把它重新添加一次。';

  @override
  String get errMemberForked => '有一台设备的记录和其他设备对不上。为了安全，建议在「设备」里把它移除，然后重新添加。';

  @override
  String get errLogRewound =>
      '这台设备的记录比你的其他设备记得的少，可能是从旧备份恢复过。为了避免出错，请在「设置」里作为新设备重新开始，然后重新添加。';

  @override
  String get errRemoveFailed => '没能移除这台设备，请稍后再试。';

  @override
  String get retry => '重试';

  @override
  String get view => '查看';

  @override
  String get moreActions => '更多';

  @override
  String get attachFiles => '发送文件';

  @override
  String get pickPhotos => '照片';

  @override
  String get pickFiles => '文件';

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
  String get loadingOlder => '正在加载更早的内容';

  @override
  String get addDevice => '添加设备';

  @override
  String get emptyAloneTitle => '添加第二台设备';

  @override
  String get emptyAloneBody => 'FerryBeam 在你自己的设备之间传文字和文件，至少需要两台。';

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
    return '等待「$device」上线';
  }

  @override
  String fileSaved(String size) {
    return '$size，已收到';
  }

  @override
  String fileSentFromHere(String size) {
    return '$size，从这台设备发出';
  }

  @override
  String fileSourceGone(String device) {
    return '原文件在「$device」上已被移动或删除';
  }

  @override
  String get fileFailed => '下载中断了';

  @override
  String get devicesEmpty => '目前只有这一台设备。';

  @override
  String get devicesFootnote => '消息只会发给你选的设备，不会到别处。';

  @override
  String get deviceId => '设备 ID';

  @override
  String get rename => '改名';

  @override
  String get renameTitle => '给这台设备改名';

  @override
  String get renameHint => '例如：书房台式机';

  @override
  String get remove => '移除';

  @override
  String removeTitle(String device) {
    return '移除「$device」？';
  }

  @override
  String get removeBody =>
      '它不会再收到新内容，也无法再和你的其他设备同步。它上面已经保存的内容不会被删除。极少数情况下，这台设备之后可能需要重新配对一次。';

  @override
  String get pairInviteTab => '从这台设备邀请';

  @override
  String get pairJoinTab => '加入另一台设备';

  @override
  String get pairInviteFootnote => '新设备加入前，这里会先请你确认。';

  @override
  String pairExpiresIn(String time) {
    return '$time 内有效';
  }

  @override
  String get pairScan => '扫描二维码';

  @override
  String get pairJoin => '加入';

  @override
  String get pairJoining => '正在加入';

  @override
  String get pairJoined => '已加入，设备正在同步。';

  @override
  String pairRequestTitle(String device) {
    return '「$device」请求加入';
  }

  @override
  String get pairAccept => '允许';

  @override
  String get pairReject => '拒绝';

  @override
  String get scanHint => '将摄像头对准另一台设备上显示的二维码';

  @override
  String get settingsDownloadSection => '接收文件';

  @override
  String get settingsAutoDownload => '自动下载';

  @override
  String get settingsAutoDownloadHint => '超过这个大小的文件，等你点「下载」才开始。';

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
  String get settingsServerUrlHint => '填写你自建的 ferrybeam-server 地址。留空则使用默认服务器。';

  @override
  String get settingsDefault => '默认';

  @override
  String get settingsUseDefault => '恢复默认';

  @override
  String get settingsUrlInvalid => '请输入以 https:// 开头的地址';

  @override
  String get settingsComputerSection => '这台电脑';

  @override
  String get settingsAutostart => '开机时启动';

  @override
  String get settingsAutostartHint => '启动后停在托盘里，不打开窗口也能接收。';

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
  String get notifyRelayTitle => '有一个大文件在等你决定';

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
  String get fileOpenFailed => '没能打开这个文件。';

  @override
  String get fileNoAppTitle => '这里打不开这个文件';

  @override
  String get fileNoAppBody => '这台设备上没有能显示这种文件的应用。可以试试用其他应用打开，或者把文件保存下来。';

  @override
  String get fileProgramTitle => '这个文件可能是一个程序';

  @override
  String get fileProgramBody =>
      '打开它会在电脑上运行程序，所以 FerryBeam 不会替你打开。如果你确定它没问题，可以在文件夹里找到它，自己双击打开，Windows 可能还会再提醒你一次。';

  @override
  String get fileSavedDone => '已保存';

  @override
  String get fileSavedToPhotos => '已存到相册';

  @override
  String get fileSaveFailed => '没能保存这个文件。';

  @override
  String exportFreeSpace(String size) {
    return '已保存。要从 FerryBeam 里删除这个文件，腾出 $size 空间吗？';
  }

  @override
  String get keepInFerryBeam => '保留';

  @override
  String get deleteFromFerryBeam => '从 FerryBeam 删除';

  @override
  String get fileRemovedLocal => '已从 FerryBeam 删除';

  @override
  String get fileRemoveFailed => '没能删除这个文件，请稍后再试。';

  @override
  String imageCounter(int index, int count) {
    return '第 $index 张，共 $count 张';
  }

  @override
  String get imagePrevious => '上一张';

  @override
  String get imageNext => '下一张';

  @override
  String get imageUnreadable => '这张图片无法在这里显示。';

  @override
  String get imageOpenInSystem => '用系统查看';

  @override
  String get share => '共享';

  @override
  String get saveToPhotos => '存储到“照片”';

  @override
  String get imageCopy => '复制图片';

  @override
  String get imageCopied => '已复制图片';

  @override
  String get imageCopyFailed => '这张图片没能复制。';

  @override
  String get settingsStorageSection => '存储空间';

  @override
  String storageUsed(String size) {
    return 'FerryBeam 占用了 $size';
  }

  @override
  String get storageUnknown => '暂时看不到 FerryBeam 占用了多少空间。';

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
    return '这台设备还剩 $size';
  }

  @override
  String get storageExplain => '收到的文件保存在 FerryBeam 里。想放到别处，在文件上点「保存」。';

  @override
  String get storageExplainDesktop =>
      '收到的文件保存在 FerryBeam 里。想放到别处，在文件上点「另存为」，或者直接把它拖到桌面或文件夹里。';

  @override
  String get storageClearOld => '清理 30 天前的文件';

  @override
  String get storageClearSaved => '清理所有已保存过的文件';

  @override
  String get storageClearOldTitle => '清理 30 天前的文件？';

  @override
  String get storageClearOldBody =>
      '30 天前收到的文件会从这台设备的 FerryBeam 里删除。你另外保存过的那份不受影响。';

  @override
  String get storageClearSavedTitle => '清理所有已保存过的文件？';

  @override
  String get storageClearSavedBody =>
      '已经保存到别处的文件会从这台设备的 FerryBeam 里删除。你保存的那份不受影响。';

  @override
  String storageFrees(String size) {
    return '可以腾出 $size。';
  }

  @override
  String get storageClear => '清理';

  @override
  String storageCleared(String size) {
    return '已腾出 $size';
  }

  @override
  String get storageNothing => '没有需要清理的文件。';

  @override
  String get storageClearFailed => '没能清理，请稍后再试。';

  @override
  String storageReminder(String size) {
    return 'FerryBeam 已经占用了 $size。可以在设置里清理旧文件。';
  }

  @override
  String get storageReminderLowDisk => '这台设备的空间快用完了。可以在设置里清理 FerryBeam 收到的文件。';

  @override
  String get storageReminderAction => '去清理';

  @override
  String get relayDownNotice => '连不上服务器，现在只能和同一个 Wi-Fi 下的设备互传。';

  @override
  String get relayDownAction => '查看设置';

  @override
  String get showInFolder => '在文件夹中显示';

  @override
  String get settingsAutostartMac => '登录时打开';

  @override
  String get settingsAutostartHintMac => '启动后停在菜单栏里，不打开窗口也能接收。';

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
  String get timelineAllOffline => '其他设备都不在线';

  @override
  String get timelineNoDevices => '还没有其他设备';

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
  String get detailStatus => '连接状态';

  @override
  String get detailLastSeen => '上次在线';

  @override
  String get removeDevice => '移除这台设备';

  @override
  String get showAll => '显示全部';

  @override
  String get fullText => '全文';

  @override
  String fileSendingTo(String device) {
    return '正在发给$device';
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
  String get allDevicesHint => '同时发给你的所有设备';

  @override
  String get conversationNoMessages => '还没有消息';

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
    return '发给「$device」';
  }

  @override
  String get composerHintAll => '发给你的所有设备';

  @override
  String get composerAlone => '添加一台设备后就能发送';

  @override
  String composerReadOnly(String device) {
    return '「$device」已经不在你的设备里了，不能再发给它。这里的内容还可以查看和删除。';
  }

  @override
  String get headerRemoved => '已不在你的设备里';

  @override
  String get conversationEmptyTitle => '这里还没有消息';

  @override
  String conversationEmptyDevice(String device) {
    return '在这里发出的文字和文件只发给「$device」。';
  }

  @override
  String get conversationEmptyAll => '在这里发出的文字和文件会同时发给你的所有设备。';

  @override
  String get deliveryWaiting => '等待对方上线';

  @override
  String get deliveryMailed => '已发出';

  @override
  String get deliveryDelivered => '已送达';

  @override
  String get deliveryFetched => '已收到';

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
      '它会从这台设备和收到它的设备上消失，FerryBeam 里的文件也会一起删除。还没收到的设备不会再收到。你另外保存过的不受影响。';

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
      '它们会从这台设备和收到它们的设备上消失，FerryBeam 里的这些文件也会一起删除。你另外保存过的不受影响。';

  @override
  String get targetTitle => '发给哪台设备？';

  @override
  String targetOne(String device) {
    return '发给「$device」？';
  }

  @override
  String targetAllBody(int count) {
    return '同时发给 $count 台设备';
  }

  @override
  String dropToSendHintTo(String device) {
    return '文件会发给「$device」';
  }

  @override
  String get dropToSendHintChoose => '松开后选择发给哪台设备';

  @override
  String get noOtherDevice => '还没有其他设备。先添加一台设备，再发送。';

  @override
  String get sendMessage => '发消息';

  @override
  String unreadCount(int count) {
    return '$count 条未读';
  }

  @override
  String fileSourcesLeft(String device) {
    return '「$device」已不在你的设备里，这个文件无法再下载。';
  }
}
