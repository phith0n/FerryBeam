// ignore: unused_import
import 'package:intl/intl.dart' as intl;

import 'l10n.dart';

// ignore_for_file: type=lint

/// The translations for Chinese (`zh`).
class L10nZh extends L10n {
  L10nZh([String locale = 'zh']) : super(locale);

  @override
  String get navTimeline => '时间线';

  @override
  String get navDevices => '设备';

  @override
  String get navSettings => '设置';

  @override
  String get routeDirect => '直连';

  @override
  String get routeRelay => '中转';

  @override
  String get routeOffline => '离线';

  @override
  String get routeDirectDetail => '设备之间直接连接';

  @override
  String get routeRelayDetail => '经中转服务器连接，速度受限';

  @override
  String get routeOfflineDetail => '现在连不上';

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
  String get errPairingInterrupted => '配对还没完成连接就断了。请生成新的二维码再试一次。';

  @override
  String get errMailboxFull => '有台设备离线太久，它在服务器上的信箱满了。它重新上线后会自动补齐。';

  @override
  String get errMailboxForbidden => '服务器拒绝转交给某台设备（它可能已被移除或尚未登记），等直接连上后会自动补齐。';

  @override
  String get shareConfirmTitle => '发送到你的所有设备？';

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
  String get startFailedStorage => '这台设备上保存的数据来自不兼容的旧版本，或者已经损坏，无法打开。';

  @override
  String get resetData => '清除本机数据并重新开始';

  @override
  String get resetDataTitle => '清除这台设备的数据？';

  @override
  String get resetDataBody => '这会删除这台设备的身份、时间线和设置，之后需要和你的其他设备重新配对。已经下载的文件不受影响。';

  @override
  String get clear => '清除';

  @override
  String get retry => '重试';

  @override
  String get view => '查看';

  @override
  String get moreActions => '更多';

  @override
  String get composerHint => '发给你的所有设备';

  @override
  String get composerHintDesktop => '发给你的所有设备。Enter 发送，Shift+Enter 换行';

  @override
  String get attachFiles => '发送文件';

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
  String get dropToSendHint => '文件会发给你的所有设备';

  @override
  String get loadingOlder => '正在加载更早的内容';

  @override
  String get noOtherDevices => '还没有其他设备。添加一台就能开始发送。';

  @override
  String get addDevice => '添加设备';

  @override
  String get emptyTitle => '这里还没有内容';

  @override
  String get emptyBody => '在任意一台设备上发出的文字和文件，都会出现在所有设备的这里。';

  @override
  String get emptyAloneTitle => '添加第二台设备';

  @override
  String get emptyAloneBody => 'FerryBeam 在你自己的设备之间传文字和文件，至少需要两台。';

  @override
  String get deleteTitle => '删除这条内容？';

  @override
  String get deleteBody => '它会从所有设备的时间线上消失。已经保存下来的文件不受影响。';

  @override
  String get download => '下载';

  @override
  String get resume => '继续下载';

  @override
  String get useRelay => '走中转';

  @override
  String get waitForDirect => '等直连';

  @override
  String get showInFolder => '在文件夹中显示';

  @override
  String filePartial(String progress) {
    return '已下载 $progress';
  }

  @override
  String fileWaitingFor(String device) {
    return '等待「$device」上线';
  }

  @override
  String fileRelayQuestion(String device, String size) {
    return '「$device」现在只能经中转连接，速度受限。这个文件有 $size。';
  }

  @override
  String fileWaitingDirect(String device) {
    return '已暂停，等与「$device」直连后继续';
  }

  @override
  String fileSaved(String size) {
    return '$size，已保存';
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
  String get devicesFootnote => '你发出的内容只会到达这里列出的设备，不会到别处。';

  @override
  String get deviceId => '设备 ID';

  @override
  String get copyId => '复制设备 ID';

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
  String get pairInviteBody =>
      '在新设备上打开 FerryBeam，选择「加入另一台设备」，然后扫描这个二维码，或粘贴下面的票据。';

  @override
  String get pairInviteFootnote => '新设备加入前，这里会先请你确认。';

  @override
  String pairExpiresIn(String time) {
    return '$time 内有效';
  }

  @override
  String get pairNewCode => '换一个新的二维码';

  @override
  String get pairCopyTicket => '复制票据';

  @override
  String get pairTicketCopied => '票据已复制';

  @override
  String get pairTicketFailed => '没能生成配对二维码。';

  @override
  String get pairJoinBody => '这台设备会离开现在的设备圈，加入对方的。这台设备上已有的时间线会保留，并同步给新的设备圈。';

  @override
  String get pairScan => '扫描二维码';

  @override
  String get pairOrPaste => '或者粘贴票据';

  @override
  String get pairJoin => '加入';

  @override
  String get pairJoining => '正在加入';

  @override
  String get pairJoined => '已加入，设备正在同步。';

  @override
  String get pairInvalidTicket => '这不是 FerryBeam 的票据。请在另一台设备上重新复制。';

  @override
  String get pairJoinFailed => '连不上另一台设备。请确认它的二维码还显示在屏幕上。';

  @override
  String pairRequestTitle(String device) {
    return '「$device」请求加入';
  }

  @override
  String get pairRequestBody => '只有当你刚刚亲手在那台设备上扫码或粘贴了票据时，才应允许。';

  @override
  String get pairAccept => '允许';

  @override
  String get pairReject => '拒绝';

  @override
  String get scanHint => '将摄像头对准另一台设备上显示的二维码';

  @override
  String get scanNoPermission => '扫码需要使用摄像头。请在系统设置里允许，或者改用粘贴票据。';

  @override
  String get scanUnavailable => '摄像头不可用，请改用粘贴票据。';

  @override
  String get settingsRelaySection => '设备之间只能经中转连接时';

  @override
  String get policyStandard => '大文件先问我';

  @override
  String get policyStandardBody => '文字和 20 MB 以下的文件直接走中转；更大的文件会暂停，等你决定。';

  @override
  String get policyDirectOnly => '文件只在直连时传';

  @override
  String get policyDirectOnlyBody => '文字仍然经中转同步；文件要等两台设备直接连上才开始传。';

  @override
  String get policyOffline => '完全不使用服务器';

  @override
  String get policyOfflineBody => '任何内容都不会离开你的局域网。设备只有在同一个 Wi-Fi 或热点下才能互相发现。';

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
  String get settingsDownloadDir => '文件保存位置';

  @override
  String get settingsServerSection => '服务器';

  @override
  String get settingsRelayUrl => '中转服务器';

  @override
  String get settingsRelayUrlHint => '填写你自建的 iroh 中转地址。留空则使用默认中转。';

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
  String get settingsServerUnused => '选择「完全不使用服务器」时，这里的设置不生效。';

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
  String get settingsDiagnostics => '连接自检';

  @override
  String get settingsDiagnosticsHint => '启动网络层，看看它能连到哪里。';

  @override
  String get settingsLicenses => '开源许可';

  @override
  String get trayShow => '打开 FerryBeam';

  @override
  String get trayQuit => '退出';

  @override
  String notifyItems(int count) {
    return '$count 条新内容';
  }

  @override
  String get notifySaved => '文件已保存';

  @override
  String get notifyRelayTitle => '有一个大文件在等你决定';

  @override
  String notifyRelayBody(String name, String size) {
    return '$name（$size）现在只能经中转传输。';
  }

  @override
  String transferCount(int count) {
    return '$count 个文件';
  }

  @override
  String get transferWaiting => '等待连接';

  @override
  String get probeTitle => '连接自检';

  @override
  String get probeRun => '重新运行';

  @override
  String get probeRunning => '正在启动网络层';

  @override
  String get probeEndpointId => '端点 ID';

  @override
  String get probeRelay => '中转';

  @override
  String get probeRelayNone => '没有连上中转';

  @override
  String get probeDirectAddrs => '直连地址';

  @override
  String get probeSockets => '绑定的套接字';

  @override
  String get probeElapsed => '连上中转耗时';

  @override
  String get probeStream => '来自 Rust 的事件流';

  @override
  String get probeStreamWaiting => '等待第一个事件';

  @override
  String get probeStorage => '下载目录写入测试';

  @override
  String get probeDiagnostics => '网络层的警告';

  @override
  String get probeNone => '无';

  @override
  String get probeFailed => '网络层没有启动成功';
}
