// Chinese and English strings, picked from the browser's language unless the
// user picked one in Settings (state/prefs.ts). Wording is
// the app's (app/lib/l10n/app_*.arb) wherever the app has the string; the
// ones marked "web" are new for the web version.

const en = {
  lang: 'en',
  cancel: 'Cancel',
  close: 'Close',
  save: 'Save',
  copy: 'Copy',
  copied: 'Copied',
  delete: 'Delete',
  retry: 'Try again',
  gotIt: 'OK',
  moreActions: 'More',
  back: 'Back',

  navMessages: 'Messages',
  navDevices: 'Devices',
  thisDevice: 'This device',
  removedDevice: 'Removed device',
  otherDevices: (n: number) => (n === 0 ? 'Other devices' : `Other devices (${n})`),
  allDevices: 'All Devices',
  allDevicesHint: 'Send to all your devices at once',
  conversationNoMessages: 'No messages yet',
  conversationRemoved: 'Removed',
  summaryFrom: (device: string, text: string) => `${device}: ${text}`,
  summaryPicture: 'Image',
  today: 'Today',
  yesterday: 'Yesterday',
  timelineOnline: (n: number) => (n === 1 ? '1 device online' : `${n} devices online`),
  timelineAllOffline: 'Your other devices are offline',
  timelineNoDevices: 'No other devices',
  headerRemoved: 'No longer one of your devices',
  conversationEmptyTitle: 'No messages here yet',
  conversationEmptyDevice: (d: string) => `Text and files you send here go only to ${d}.`,
  conversationEmptyAll: 'Text and files you send here go to all your devices at once.',
  emptyAloneTitle: 'Add a second device',
  emptyAloneBody: 'FerryBeam transfers text and files between your own devices. At least two devices are required.',
  composerHintTo: (d: string) => `Message ${d}`,
  composerHintAll: 'Send to all your devices',
  composerAlone: 'Add a device to start sending',
  composerReadOnly: (d: string) =>
    `${d} is no longer one of your devices, so nothing can be sent to it. Existing content can still be viewed and deleted.`,
  attachFiles: 'Add files',
  send: 'Send',
  removeAttachment: 'Remove',
  view: 'View',
  dropToSend: 'Drop to add files',
  dropToSendHintTo: (d: string) => `Then press Send to send them to ${d}`,
  dropToSendHintAll: 'Then press Send to send them to all your devices',
  noOtherDevice: 'No other devices yet. Add a device, then send.',
  loadingOlder: 'Loading earlier messages',
  newEntries: (n: number) => (n === 1 ? '1 new message' : `${n} new messages`),
  jumpToLatest: 'Back to latest',
  unreadCount: (n: number) => `${n} unread`,
  showAll: 'Show all',
  showLess: 'Show less', // web
  preparingSend: (done: number, total: number, pct: number) => `Preparing to send ${done} of ${total} · ${pct}%`,
  preparingSendOne: (pct: number) => `Preparing to send · ${pct}%`,

  deliveryWaiting: 'Waiting for it to come online',
  deliverySent: 'Sent',
  deliveryDelivered: 'Delivered',
  deliveryExpired: 'Not delivered',
  deliveryRefused: 'Couldn’t be sent',
  deliveryCancelled: 'Canceled',
  deliveryCount: (done: number, total: number) => `Delivered ${done}/${total}`,
  deliveryCountFailed: (n: number) => `${n} not delivered`,
  deliveryDetailsTitle: 'Delivery status',
  deleteEverywhere: 'Delete from all devices',
  deleteEverywhereTitle: 'Delete from all devices?',
  deleteEverywhereBody:
    'It will be deleted from this device and from the devices that received it, along with the file kept in FerryBeam. Devices that haven’t received it yet won’t get it. Copies you saved elsewhere aren’t affected.',

  picturesReceived: (done: number, total: number) => `${done} of ${total} received`,
  picturesNotDownloaded: (n: number) => (n === 1 ? '1 image not downloaded' : `${n} images not downloaded`),
  picturesGone: (n: number) => (n === 1 ? '1 image is no longer available' : `${n} images are no longer available`),
  picturesDelete: (n: number) => `Delete these ${n} images`,
  picturesDeleteEverywhere: (n: number) => `Delete these ${n} images from all devices`,
  picturesDeleteEverywhereTitle: (n: number) => `Delete these ${n} images from all devices?`,
  picturesDeleteEverywhereBody:
    'They will be deleted from this device and from the devices that received them, along with the files kept in FerryBeam. Copies you saved elsewhere aren’t affected.',

  download: 'Download',
  resume: 'Resume',
  filePartial: (p: string) => `${p} downloaded`,
  fileWaitingFor: (d: string) => `Waiting for ${d} to come online`,
  fileSaved: (size: string) => `${size}, received`,
  fileSentFromHere: (size: string) => `${size}, sent from this device`,
  fileSourceGone: (d: string) => `The original was moved or deleted on ${d}`,
  fileSourcesLeft: (d: string) => `${d} is no longer one of your devices, so this file can’t be downloaded.`,
  fileFailed: 'Download interrupted',
  fileSave: 'Save',
  fileSaveFailed: 'The file couldn’t be saved.',
  fileSendingTo: (d: string) => `Sending to ${d}`,
  imageUnreadable: 'This image can’t be displayed here.',
  errInsufficientSpace: 'Not enough space in this browser. Delete some files from FerryBeam, then select Try again.', // web
  errTooLarge: 'This file is larger than 64 GiB, the maximum size for a single file, and can’t be sent.',
  fileHashMismatch: 'The received content didn’t match the original file and was discarded. You can try again.',
  useRelay: 'Download now', // web: nothing faster comes, so no "(slower)"
  // web: the browser always goes through FerryBeam's server; nothing faster comes.
  fileSlowQuestion: (eta: string) =>
    `This file is large, and the web version transfers it slowly: it will take ${eta}. Select Download now to start.`,
  fileWaitingConfirm: 'This file is large, so it waits until you select Download now.', // web
  fileSlowEta: (eta: string) => `Time left: ${eta}. The FerryBeam app is faster.`, // web
  fileSlowLong: 'This may take a long time. The FerryBeam app is faster.', // web
  fileTooLargeForWeb:
    'This file is too large for the web version (over 100 MB). Download it in the FerryBeam app on another device.', // web
  sendTooLargeForWeb: (names: string) =>
    `Files over 100 MB can’t be sent from the web version: ${names}. Use the FerryBeam app for large files.`, // web
  // The eta* strings are complete phrases: callers put no "about" in front.
  etaUnderMinute: 'less than a minute',
  etaMinutes: (n: number) => (n === 1 ? 'about 1 minute' : `about ${n} minutes`),
  etaHours: (n: number) => (n === 1 ? 'about 1 hour' : `about ${n} hours`),
  etaLong: 'a long time',
  remainingSeconds: (n: number) => `${n} s left`,
  remainingMinutes: (n: number) => `${n} min left`,
  remainingHours: (n: number) => `${n} h left`,

  routeConnected: 'Connected', // web: every connection of the web version goes through the server
  routeOffline: 'Not connected',
  routeConnectedDetail:
    'Connected through FerryBeam’s server. The web version always connects this way, so files move more slowly than between the apps.', // web
  routeOfflineDetail: 'Can’t connect. Make sure FerryBeam is open on that device and it is online.', // web

  addDevice: 'Add device',
  pairHowTo: 'Open Add device on both devices, then scan one device’s code with the other, or paste its pairing code.',
  firstRunTitle: 'Add this browser to your devices', // web
  firstRunScan:
    'On your phone, open FerryBeam, go to Devices, select Add device, then Scan code and point the camera at this code.', // web
  firstRunOr: 'Or, on a computer, paste the pairing code from its Add device page here.', // web
  firstRunNote: 'This page is one of your devices while it is open. Nothing is installed.', // web
  pairCopyTicket: 'Copy pairing code',
  pairCodeHidden: 'Pairing code, partly hidden',
  pairAdd: 'Add',
  pairAdding: 'Adding',
  pairAdded: (d: string) => `Added “${d}”`,
  pairTicketCopied: 'Pairing code copied',
  pairTicketFailed: 'Couldn’t create a pairing code. Try again.',
  pairQr: 'Pairing QR code', // web
  pairOrPaste: 'Paste the pairing code from the other device',
  pairInvalidTicket: 'This isn’t a FerryBeam pairing code. Copy it again from the other device.',
  pairJoinFailed:
    'Couldn’t connect to the other device. Make sure it is still on the Add device page and connected to the internet.', // web
  pairRequestTitle: (d: string) => `${d} wants to join`,
  pairRequestBody: 'Allow only if you just pasted this device’s pairing code on that device yourself.',
  pairAccept: 'Allow',
  pairReject: 'Decline',

  devicesEmpty: 'This is your only device.',
  devicesFootnote: 'Messages are sent only to the devices you choose.',
  deviceId: 'Device ID',
  rename: 'Rename',
  renameTitle: 'Rename this device',
  renameHint: 'For example: Office browser', // web
  renameDuplicate: 'Another device already has this name', // web
  remove: 'Remove',
  removeTitle: (d: string) => `Remove ${d}?`,
  removeBody:
    'It will no longer receive new content or sync with your other devices. Content already saved on it isn’t deleted. In rare cases, this device may need to be paired again afterward.',
  removeDevice: 'Remove this device',
  removing: (d: string) => `Removing ${d}…`,
  removedDone: (d: string) => `${d} removed`,
  errRemoveFailed: 'Couldn’t remove the device. Try again later.',
  detailStatus: 'Connection',
  sendMessage: 'Send message',
  platformWindows: 'Windows PC',
  platformMac: 'Mac',
  platformLinux: 'Linux computer',
  platformAndroid: 'Android phone or tablet',
  platformIphone: 'iPhone or iPad',
  platformCli: 'Command-line program',
  platformWeb: 'Web browser', // web

  resetDevice: 'Reset this device', // web
  resetDeviceTitle: 'Reset this device?', // web
  resetDeviceBody:
    'This browser leaves your devices, and everything FerryBeam keeps in it is deleted: history and received files. Files you already saved aren’t affected. To use FerryBeam here again, pair this browser again.', // web
  resetDeviceConfirm: 'Reset', // web
  resettingDevice: 'Resetting…', // web

  navSettings: 'Settings',
  settingsDeviceName: 'Device name', // web
  settingsFiles: 'Files', // web
  settingsAutoDownload: 'Download automatically',
  // web: a browser downloads larger files only after the user agrees, whatever the limit
  settingsAutoDownloadOn: (size: string) =>
    `Files up to ${size} download as soon as they arrive. Larger ones download when you choose.`, // web
  settingsAutoDownloadOff: 'Files download only when you choose.', // web
  settingsStorage: 'Storage',
  storageUsed: (size: string) => `FerryBeam is using ${size}`,
  storageUnknown: 'Can’t determine how much space FerryBeam is using.',
  storageFileCount: (n: number) => (n === 1 ? '1 file' : `${n} files`),
  storageBrowserFree: (size: string) => `${size} available in this browser`, // web
  storageExplain: 'Received files are kept in this browser. To keep a file elsewhere, select Save on it.', // web
  storageClearOld: 'Clear files older than 30 days',
  storageClearSaved: 'Clear all files you’ve already saved',
  storageClearOldTitle: 'Clear files older than 30 days?',
  storageClearOldBody:
    'Files received more than 30 days ago will be deleted from FerryBeam in this browser. Copies you saved elsewhere aren’t affected.', // web
  storageClearSavedTitle: 'Clear all files you’ve already saved?',
  storageClearSavedBody:
    'Files you’ve already saved elsewhere will be deleted from FerryBeam in this browser. The copies you saved aren’t affected.', // web
  storageFrees: (size: string) => `This frees up ${size}.`,
  storageClear: 'Clear',
  storageCleared: (size: string) => `Freed up ${size}`,
  storageNothing: 'No files to clear.',
  storageClearFailed: 'Couldn’t clear the files. Try again later.',
  settingsEnterSends: 'Press Enter to send', // web
  settingsEnterSendsOn: 'Shift+Enter starts a new line.', // web
  settingsEnterSendsOff: (keys: string) => `Enter starts a new line. ${keys} sends.`, // web
  settingsAppearance: 'Appearance', // web
  settingsTheme: 'Theme', // web
  themeSystem: 'Follow system', // web
  themeLight: 'Light', // web
  themeDark: 'Dark', // web
  settingsLanguage: 'Language', // web
  languageSystem: 'Follow browser', // web
  settingsAbout: 'About',
  settingsVersion: (version: string) => `Version ${version}`,

  // web: the browser has no local network to fall back on
  serviceDown:
    'Can’t reach FerryBeam’s server, so this page can’t exchange anything with your other devices right now. Check this computer’s internet connection. FerryBeam reconnects by itself.',
  removedBanner:
    'This device is no longer paired with your other devices. Content already on it is kept. Add it again to keep using it.',
  webNote:
    'FerryBeam keeps this device in this browser. It receives only while this page is open, and clearing this browser’s browsing data deletes it.', // web

  starting: 'Starting FerryBeam', // web
  startFailed: 'FerryBeam couldn’t start.',
  startFailedStorage:
    'The data saved on this device is damaged or can’t be read by this version of FerryBeam, so it can’t be opened.',
  resetData: 'Clear this device’s data and start over',
  resetDataTitle: 'Clear this device’s data?',
  resetDataBody:
    'Everything FerryBeam keeps in this browser will be deleted: history and received files. This can’t be undone. Files you saved elsewhere aren’t affected. You’ll need to pair this browser with your other devices again.',
  clear: 'Clear',
  errDetails: 'Details',
  unsupportedTitle: 'This browser can’t run FerryBeam', // web
  unsupportedBody:
    'FerryBeam needs a recent version of Chrome, Edge, Firefox or Safari. Update this browser, or open this page in one of those. In a private window some browsers don’t allow it either.', // web
  otherTabTitle: 'FerryBeam is open in another tab', // web
  otherTabBody:
    'This browser can run FerryBeam in one tab at a time. Switch to the other tab, or close it: this tab then continues by itself.', // web
  leaveWhileBusy: 'Files are still being transferred. Leaving this page stops them.', // web

  errGeneric: 'Something went wrong and the action wasn’t completed. Try again later.',
  errInvalidArgument: 'The action wasn’t completed because some content isn’t valid. Check it and try again.',
  errTicketExpired: 'The pairing code has expired. Scan or copy it again.',
  errTicketRefused: 'The pairing code is invalid. It may have been used or is no longer valid. Scan or copy it again.',
  errPairingRejected: 'The other device declined the request to join.',
  errPairingTimeout: 'The other device didn’t respond. Select Allow on it, then try again.',
  errPairingInterrupted:
    'The connection to the other device was lost, so pairing wasn’t completed. Keep the other device on the Add device page and try again.',
  errPairingBusy: 'Another attempt to add a device is still in progress. Wait a few seconds, then try again.',
  errNotMember: 'That device is no longer in your device list.',
  errNotFound: 'This item can’t be found. It may have been deleted.',
  errInvalidState: 'This action isn’t available right now. Try again later.',
  errTooLargeGeneric: 'This content is too large to send.',
  errSourceGone: 'The original file was moved or deleted and can’t be sent.',
  errIdentity: 'Couldn’t read this device’s identity.',
  errStorage: 'Couldn’t read the data saved on this device.',
  errIo: 'Couldn’t read or write a file in this browser’s storage.', // web
  errNetwork: 'A network error occurred. Check your connection and try again.',
  errProtocol:
    'The other device sent data this device can’t read. The two devices may be running different versions of FerryBeam. Update both to the latest version.',
  errCrypto: 'A received item couldn’t be verified and was ignored.',
  errUnsupported: 'This feature isn’t available yet.',
  errShutdown: 'FerryBeam is shutting down.',
  errRemoved: 'This device is no longer paired with your other devices. Add it again to keep using it.',
  errNoSource:
    'No device can provide this file right now. The download continues when the device that sent it is online.',
  errMailboxFull:
    'One of your devices has been offline for a long time, and no more content can be held for it right now. It syncs automatically when it’s back online. No action is needed.',
  errMailboxForbidden:
    'One of your devices can’t receive new content right now. It syncs automatically once it connects to this device. If it was removed, you can ignore this message.',
};

export type Strings = typeof en;

const zh: Strings = {
  lang: 'zh-CN',
  cancel: '取消',
  close: '关闭',
  save: '保存',
  copy: '复制',
  copied: '已复制',
  delete: '删除',
  retry: '重试',
  gotIt: '好',
  moreActions: '更多',
  back: '返回',

  navMessages: '消息',
  navDevices: '设备',
  thisDevice: '此设备',
  removedDevice: '已移除的设备',
  otherDevices: (n) => (n === 0 ? '其他设备' : `其他设备（${n}）`),
  allDevices: '所有设备',
  allDevicesHint: '同时发送给所有设备',
  conversationNoMessages: '暂无消息',
  conversationRemoved: '已移除',
  summaryFrom: (device, text) => `${device}：${text}`,
  summaryPicture: '图片',
  today: '今天',
  yesterday: '昨天',
  timelineOnline: (n) => `${n} 台设备在线`,
  timelineAllOffline: '其他设备均不在线',
  timelineNoDevices: '暂无其他设备',
  headerRemoved: '已不在你的设备中',
  conversationEmptyTitle: '此处暂无消息',
  conversationEmptyDevice: (d) => `在此处发送的文字和文件仅发送给“${d}”。`,
  conversationEmptyAll: '在此处发送的文字和文件将同时发送给你的所有设备。',
  emptyAloneTitle: '添加第二台设备',
  emptyAloneBody: 'FerryBeam 用于在你自己的设备之间传输文字和文件，至少需要两台设备。',
  composerHintTo: (d) => `发送给“${d}”`,
  composerHintAll: '发送给所有设备',
  composerAlone: '添加设备后即可发送',
  composerReadOnly: (d) => `“${d}”已不在你的设备中，无法再向其发送内容。此处的内容仍可查看和删除。`,
  attachFiles: '添加文件',
  send: '发送',
  removeAttachment: '移除',
  view: '查看',
  dropToSend: '松开以添加文件',
  dropToSendHintTo: (d) => `再按发送，发给“${d}”`,
  dropToSendHintAll: '再按发送，发给所有设备',
  noOtherDevice: '暂无其他设备。请先添加设备，然后发送。',
  loadingOlder: '正在加载更早的内容',
  newEntries: (n) => `${n} 条新消息`,
  jumpToLatest: '回到最新',
  unreadCount: (n) => `${n} 条未读`,
  showAll: '显示全部',
  showLess: '收起',
  preparingSend: (done, total, pct) => `正在准备发送：第 ${done} 个，共 ${total} 个 · ${pct}%`,
  preparingSendOne: (pct) => `正在准备发送 · ${pct}%`,

  deliveryWaiting: '等待对方上线',
  deliverySent: '已发出',
  deliveryDelivered: '已送达',
  deliveryExpired: '未送达',
  deliveryRefused: '发送失败',
  deliveryCancelled: '已取消',
  deliveryCount: (done, total) => `已送达 ${done}/${total}`,
  deliveryCountFailed: (n) => `${n} 台未送达`,
  deliveryDetailsTitle: '送达情况',
  deleteEverywhere: '从所有设备删除',
  deleteEverywhereTitle: '从所有设备删除？',
  deleteEverywhereBody:
    '此内容将从此设备和已收到它的设备上删除，FerryBeam 中的文件也将一并删除。尚未收到的设备将不再收到。你另行保存的副本不受影响。',

  picturesReceived: (done, total) => `已收到 ${done} / ${total}`,
  picturesNotDownloaded: (n) => `${n} 张未下载`,
  picturesGone: (n) => `${n} 张已无法查看`,
  picturesDelete: (n) => `删除这 ${n} 张图片`,
  picturesDeleteEverywhere: (n) => `从所有设备删除这 ${n} 张图片`,
  picturesDeleteEverywhereTitle: (n) => `从所有设备删除这 ${n} 张图片？`,
  picturesDeleteEverywhereBody:
    '这些图片将从此设备和已收到它们的设备上删除，FerryBeam 中的相应文件也将一并删除。你另行保存的副本不受影响。',

  download: '下载',
  resume: '继续下载',
  filePartial: (p) => `已下载 ${p}`,
  fileWaitingFor: (d) => `等待“${d}”上线`,
  fileSaved: (size) => `${size}，已收到`,
  fileSentFromHere: (size) => `${size}，从此设备发出`,
  fileSourceGone: (d) => `原文件在“${d}”上已被移动或删除`,
  fileSourcesLeft: (d) => `“${d}”已不在你的设备中，无法再下载此文件。`,
  fileFailed: '下载已中断',
  fileSave: '保存',
  fileSaveFailed: '无法保存此文件。',
  fileSendingTo: (d) => `正在发送给${d}`,
  imageUnreadable: '无法在此处显示此图片。',
  errInsufficientSpace: '此浏览器的存储空间不足。请从 FerryBeam 中删除一些文件，然后选择“重试”。',
  errTooLarge: '此文件超过 64 GiB 的单个文件大小上限，无法传输。',
  fileHashMismatch: '接收的内容与原文件不一致，已丢弃。可以重试。',
  useRelay: '立即下载',
  fileSlowQuestion: (eta) => `文件较大，网页版传输较慢，预计需要${eta}。选择“立即下载”后开始。`,
  fileWaitingConfirm: '文件较大，选择“立即下载”后开始。',
  fileSlowEta: (eta) => `预计还需${eta}。FerryBeam 应用传输更快。`,
  fileSlowLong: '可能需要较长时间。FerryBeam 应用传输更快。',
  fileTooLargeForWeb: '此文件超过 100 MB，网页版无法传输。请在另一台设备上的 FerryBeam 应用中下载。',
  sendTooLargeForWeb: (names) => `网页版无法发送超过 100 MB 的文件：${names}。大文件请使用 FerryBeam 应用发送。`,
  etaUnderMinute: '不到 1 分钟',
  etaMinutes: (n) => `${n} 分钟`,
  etaHours: (n) => `${n} 小时`,
  etaLong: '较长时间',
  remainingSeconds: (n) => `剩余 ${n} 秒`,
  remainingMinutes: (n) => `剩余 ${n} 分钟`,
  remainingHours: (n) => `剩余 ${n} 小时`,

  routeConnected: '已连接',
  routeOffline: '未连接',
  routeConnectedDetail: '通过 FerryBeam 的服务器连接。网页版始终以这种方式连接，传输文件比应用之间慢。',
  routeOfflineDetail: '无法连接。请确认该设备已打开 FerryBeam 并已联网。',

  addDevice: '添加设备',
  pairHowTo: '在两台设备上打开“添加设备”，用一台扫描另一台的二维码，或粘贴其配对码。',
  firstRunTitle: '将此浏览器添加到你的设备',
  firstRunScan: '在手机上打开 FerryBeam，进入“设备”，选择“添加设备”，再选择“扫描二维码”，对准此二维码。',
  firstRunOr: '也可以在电脑上打开“添加设备”，复制配对码并粘贴到这里。',
  firstRunNote: '此页面打开期间就是你的一台设备，无需安装。',
  pairCopyTicket: '复制配对码',
  pairCodeHidden: '配对码，已隐藏一部分',
  pairAdd: '添加',
  pairAdding: '正在添加',
  pairAdded: (d) => `已添加“${d}”`,
  pairTicketCopied: '配对码已复制',
  pairTicketFailed: '无法生成配对码。请重试。',
  pairQr: '配对二维码',
  pairOrPaste: '粘贴另一台设备的配对码',
  pairInvalidTicket: '这不是 FerryBeam 配对码。请在另一台设备上重新复制。',
  pairJoinFailed: '无法连接另一台设备。请确认该设备仍停留在“添加设备”页面，并已联网。',
  pairRequestTitle: (d) => `“${d}”请求加入`,
  pairRequestBody: '仅当你刚刚在该设备上粘贴了此设备的配对码时，才选择“允许”。',
  pairAccept: '允许',
  pairReject: '拒绝',

  devicesEmpty: '目前只有此设备。',
  devicesFootnote: '消息仅发送到你选择的设备，不会发往其他位置。',
  deviceId: '设备 ID',
  rename: '重命名',
  renameTitle: '重命名此设备',
  renameHint: '例如：办公室浏览器',
  renameDuplicate: '已有设备使用这个名字',
  remove: '移除',
  removeTitle: (d) => `移除“${d}”？`,
  removeBody:
    '该设备将不再接收新内容，也无法再与你的其他设备同步。该设备上已保存的内容不会被删除。在极少数情况下，此设备之后可能需要重新配对。',
  removeDevice: '移除设备',
  removing: (d) => `正在移除“${d}”…`,
  removedDone: (d) => `已移除“${d}”`,
  errRemoveFailed: '无法移除该设备。请稍后重试。',
  detailStatus: '连接状态',
  sendMessage: '发送消息',
  platformWindows: 'Windows 电脑',
  platformMac: 'Mac',
  platformLinux: 'Linux 电脑',
  platformAndroid: 'Android 手机或平板',
  platformIphone: 'iPhone 或 iPad',
  platformCli: '命令行程序',
  platformWeb: '网页浏览器',

  resetDevice: '重置此设备',
  resetDeviceTitle: '重置此设备？',
  resetDeviceBody:
    '此浏览器将离开你的设备，FerryBeam 在其中保存的记录和接收的文件都将被删除。已保存的文件不受影响。之后如需在此使用 FerryBeam，需要重新配对。',
  resetDeviceConfirm: '重置',
  resettingDevice: '正在重置…',

  navSettings: '设置',
  settingsDeviceName: '设备名称',
  settingsFiles: '文件',
  settingsAutoDownload: '自动下载',
  settingsAutoDownloadOn: (size) => `不超过 ${size} 的文件收到后自动下载，更大的文件在你选择后下载。`,
  settingsAutoDownloadOff: '文件在你选择后才下载。',
  settingsStorage: '存储空间',
  storageUsed: (size) => `FerryBeam 已占用 ${size}`,
  storageUnknown: '暂时无法获取 FerryBeam 占用的空间。',
  storageFileCount: (n) => `${n} 个文件`,
  storageBrowserFree: (size) => `此浏览器中还可使用 ${size}`,
  storageExplain: '接收的文件保存在此浏览器中。如需存放到其他位置，请在文件上选择“保存”。',
  storageClearOld: '清理 30 天前的文件',
  storageClearSaved: '清理所有已保存的文件',
  storageClearOldTitle: '清理 30 天前的文件？',
  storageClearOldBody: '30 天前接收的文件将从此浏览器的 FerryBeam 中删除。你另行保存的副本不受影响。',
  storageClearSavedTitle: '清理所有已保存的文件？',
  storageClearSavedBody: '已保存到其他位置的文件将从此浏览器的 FerryBeam 中删除。你保存的副本不受影响。',
  storageFrees: (size) => `可释放 ${size}。`,
  storageClear: '清理',
  storageCleared: (size) => `已释放 ${size}`,
  storageNothing: '没有需要清理的文件。',
  storageClearFailed: '清理失败。请稍后重试。',
  settingsEnterSends: '按 Enter 发送',
  settingsEnterSendsOn: '按 Shift+Enter 换行。',
  settingsEnterSendsOff: (keys) => `按 Enter 换行，按 ${keys} 发送。`,
  settingsAppearance: '外观',
  settingsTheme: '主题',
  themeSystem: '跟随系统',
  themeLight: '浅色',
  themeDark: '深色',
  settingsLanguage: '语言',
  languageSystem: '跟随浏览器',
  settingsAbout: '关于',
  settingsVersion: (version) => `版本 ${version}`,

  serviceDown: '无法连接到 FerryBeam 的服务器，此页面暂时无法与你的其他设备互传。请检查此电脑的网络连接，恢复后会自动重新连接。',
  removedBanner: '此设备已不再与你的其他设备配对，已有的内容仍然保留。重新添加即可继续使用。',
  webNote: 'FerryBeam 将此设备保存在此浏览器中。仅在此页面打开时接收内容；清除此浏览器的浏览数据会删除此设备。',

  starting: '正在启动 FerryBeam',
  startFailed: 'FerryBeam 无法启动。',
  startFailedStorage: '此设备上保存的数据已损坏，或当前版本无法读取，因此无法打开。',
  resetData: '清除此设备的数据并重新开始',
  resetDataTitle: '清除此设备的数据？',
  resetDataBody:
    'FerryBeam 在此浏览器中保存的记录和接收的文件都将被删除，且无法恢复。已保存到其他位置的文件不受影响。之后需要与其他设备重新配对。',
  clear: '清除',
  errDetails: '详细信息',
  unsupportedTitle: '此浏览器无法运行 FerryBeam',
  unsupportedBody:
    'FerryBeam 需要较新版本的 Chrome、Edge、Firefox 或 Safari。请更新此浏览器，或改用上述浏览器打开此页面。部分浏览器的无痕窗口也不支持。',
  otherTabTitle: 'FerryBeam 已在另一个标签页中打开',
  otherTabBody: '此浏览器一次只能在一个标签页中运行 FerryBeam。请切换到另一个标签页，或将其关闭，此标签页随后会自动继续。',
  leaveWhileBusy: '仍有文件正在传输。离开此页面将中断传输。',

  errGeneric: '出现问题，操作未完成。请稍后重试。',
  errInvalidArgument: '操作未完成：部分内容不符合要求。请检查后重试。',
  errTicketExpired: '配对码已过期。请重新扫描或复制。',
  errTicketRefused: '配对码无效，可能已使用或已失效。请重新扫描或复制。',
  errPairingRejected: '另一台设备拒绝了加入请求。',
  errPairingTimeout: '另一台设备未响应。请在该设备上选择“允许”，然后重试。',
  errPairingInterrupted: '和另一台设备的连接断开了，配对没有完成。请让另一台设备停留在“添加设备”页面，再试一次。',
  errPairingBusy: '还有一次添加设备在进行中，请等几秒再试。',
  errNotMember: '该设备已不在你的设备列表中。',
  errNotFound: '找不到此内容，可能已被删除。',
  errInvalidState: '目前无法执行此操作。请稍后重试。',
  errTooLargeGeneric: '内容过大，无法发送。',
  errSourceGone: '原文件已被移动或删除，无法传输。',
  errIdentity: '无法读取此设备的身份信息。',
  errStorage: '无法读取此设备上保存的数据。',
  errIo: '读写此浏览器中的文件时出错。',
  errNetwork: '网络连接出现问题。请检查网络后重试。',
  errProtocol: '无法识别另一台设备发来的数据，两台设备的 FerryBeam 版本可能不同。请将两台设备都更新到最新版本。',
  errCrypto: '收到的一项内容无法通过验证，已忽略。',
  errUnsupported: '此功能暂不可用。',
  errShutdown: 'FerryBeam 正在关闭。',
  errRemoved: '此设备已不再与你的其他设备配对。重新添加即可继续使用。',
  errNoSource: '目前没有设备可以提供此文件。发送此文件的设备上线后将自动继续。',
  errMailboxFull: '有一台设备长时间未上线，暂时无法为其保存更多内容。该设备上线后将自动同步，无需任何操作。',
  errMailboxForbidden: '有一台设备暂时无法接收新内容。该设备与此设备连接后将自动同步；如果该设备已被移除，可忽略此提示。',
};

export type Language = 'zh' | 'en';

/** `zh` for any Chinese browser language that comes first, else English. */
export function pickLanguage(languages: readonly string[]): Language {
  for (const lang of languages) {
    const l = lang.toLowerCase();
    if (l.startsWith('zh')) return 'zh';
    if (l.startsWith('en')) return 'en';
  }
  return 'en';
}

const langs =
  typeof navigator === 'undefined' || !navigator.language
    ? ['en']
    : navigator.languages?.length
      ? navigator.languages
      : [navigator.language];

/**
 * The browser's language. The page shows it unless the user picked another
 * one in Settings; the default device name always follows it (`defaultDeviceName`).
 */
export const browserLanguage: Language = pickLanguage(langs);

/** The strings of one language. */
export function stringsFor(language: Language): Strings {
  return language === 'zh' ? zh : en;
}

// The language on screen. `setLanguage` changes all three; modules that
// import them see the new values (live bindings), from the next render on.
export let lang: Language = browserLanguage;
export let t: Strings = stringsFor(lang);
export let locale: string | undefined = lang === 'zh' ? 'zh-CN' : undefined;

/** Shows the page in `language` from the next render on. */
export function setLanguage(language: Language): void {
  lang = language;
  t = stringsFor(language);
  locale = language === 'zh' ? 'zh-CN' : undefined;
  if (typeof document !== 'undefined') document.documentElement.lang = t.lang;
}

/**
 * The sentence under "couldn't start" for a start that failed with `code`;
 * null: the title alone. `io` at start is nearly always the core's module
 * failing to load (the page sends every failure that is not the core's as
 * `io`), so it does not get the "couldn't read or write a file" sentence.
 */
export function startFailureText(code: string): string | null {
  return code === 'io' ? null : localizedError(code);
}

/** Wording for core error codes the user can act on; null: none. */
export function localizedError(code: string): string | null {
  const map: Record<string, string> = {
    invalid_argument: t.errInvalidArgument,
    invalid_ticket: t.pairInvalidTicket,
    ticket_expired: t.errTicketExpired,
    ticket_refused: t.errTicketRefused,
    pairing_rejected: t.errPairingRejected,
    pairing_timeout: t.errPairingTimeout,
    pairing_unreachable: t.pairJoinFailed,
    pairing_interrupted: t.errPairingInterrupted,
    pairing_busy: t.errPairingBusy,
    not_member: t.errNotMember,
    no_recipients: t.noOtherDevice,
    not_found: t.errNotFound,
    invalid_state: t.errInvalidState,
    data_dir_locked: t.otherTabTitle,
    too_large: t.errTooLargeGeneric,
    source_unavailable: t.errSourceGone,
    hash_mismatch: t.fileHashMismatch,
    key_protector: t.errIdentity,
    storage: t.errStorage,
    io: t.errIo,
    network: t.errNetwork,
    protocol: t.errProtocol,
    crypto: t.errCrypto,
    unsupported: t.errUnsupported,
    shutdown: t.errShutdown,
    removed_from_circle: t.errRemoved,
    no_source: t.errNoSource,
    mailbox_full: t.errMailboxFull,
    mailbox_forbidden: t.errMailboxForbidden,
    insufficient_space: t.errInsufficientSpace,
  };
  return map[code] ?? null;
}

export function errorText(code: string): string {
  return localizedError(code) ?? t.errGeneric;
}
