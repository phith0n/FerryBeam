// GENERATED CODE - DO NOT MODIFY BY HAND
// coverage:ignore-file
// ignore_for_file: type=lint, type=warning, deprecated_member_use, deprecated_member_use_from_same_package
// ignore_for_file: unused_element, deprecated_member_use, deprecated_member_use_from_same_package, use_function_type_syntax_for_parameters, unnecessary_const, avoid_init_to_null, invalid_override_different_default_values_named, prefer_expression_function_bodies, annotate_overrides, invalid_annotation_target, unnecessary_question_mark

part of 'node.dart';

// **************************************************************************
// FreezedGenerator
// **************************************************************************

// GENERATED CODE - DO NOT MODIFY BY HAND
// dart format off
T _$identity<T>(T value) => value;
/// @nodoc
mixin _$FbBleCommand {





@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is FbBleCommand);
}


@override
int get hashCode => runtimeType.hashCode;

@override
String toString() {
    return 'FbBleCommand()';
}


}

/// @nodoc
class $FbBleCommandCopyWith<$Res>  {
$FbBleCommandCopyWith(FbBleCommand _, $Res Function(FbBleCommand) __);
}


/// Adds pattern-matching-related methods to [FbBleCommand].
extension FbBleCommandPatterns on FbBleCommand {
/// A variant of `map` that fallback to returning `orElse`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeMap<TResult extends Object?>({TResult Function( FbBleCommand_Start value)?  start,TResult Function( FbBleCommand_Stop value)?  stop,TResult Function( FbBleCommand_Send value)?  send,TResult Function( FbBleCommand_Disconnect value)?  disconnect,required TResult orElse(),}){
final _that = this;
switch (_that) {
case FbBleCommand_Start() when start != null:
return start(_that);case FbBleCommand_Stop() when stop != null:
return stop(_that);case FbBleCommand_Send() when send != null:
return send(_that);case FbBleCommand_Disconnect() when disconnect != null:
return disconnect(_that);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// Callbacks receives the raw object, upcasted.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case final Subclass2 value:
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult map<TResult extends Object?>({required TResult Function( FbBleCommand_Start value)  start,required TResult Function( FbBleCommand_Stop value)  stop,required TResult Function( FbBleCommand_Send value)  send,required TResult Function( FbBleCommand_Disconnect value)  disconnect,}){
final _that = this;
switch (_that) {
case FbBleCommand_Start():
return start(_that);case FbBleCommand_Stop():
return stop(_that);case FbBleCommand_Send():
return send(_that);case FbBleCommand_Disconnect():
return disconnect(_that);}
}
/// A variant of `map` that fallback to returning `null`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? mapOrNull<TResult extends Object?>({TResult? Function( FbBleCommand_Start value)?  start,TResult? Function( FbBleCommand_Stop value)?  stop,TResult? Function( FbBleCommand_Send value)?  send,TResult? Function( FbBleCommand_Disconnect value)?  disconnect,}){
final _that = this;
switch (_that) {
case FbBleCommand_Start() when start != null:
return start(_that);case FbBleCommand_Stop() when stop != null:
return stop(_that);case FbBleCommand_Send() when send != null:
return send(_that);case FbBleCommand_Disconnect() when disconnect != null:
return disconnect(_that);case _:
  return null;

}
}
/// A variant of `when` that fallback to an `orElse` callback.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeWhen<TResult extends Object?>({TResult Function( bool scan)?  start,TResult Function()?  stop,TResult Function( int link,  Uint8List data)?  send,TResult Function( int link,  bool ban)?  disconnect,required TResult orElse(),}) {final _that = this;
switch (_that) {
case FbBleCommand_Start() when start != null:
return start(_that.scan);case FbBleCommand_Stop() when stop != null:
return stop();case FbBleCommand_Send() when send != null:
return send(_that.link,_that.data);case FbBleCommand_Disconnect() when disconnect != null:
return disconnect(_that.link,_that.ban);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// As opposed to `map`, this offers destructuring.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case Subclass2(:final field2):
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult when<TResult extends Object?>({required TResult Function( bool scan)  start,required TResult Function()  stop,required TResult Function( int link,  Uint8List data)  send,required TResult Function( int link,  bool ban)  disconnect,}) {final _that = this;
switch (_that) {
case FbBleCommand_Start():
return start(_that.scan);case FbBleCommand_Stop():
return stop();case FbBleCommand_Send():
return send(_that.link,_that.data);case FbBleCommand_Disconnect():
return disconnect(_that.link,_that.ban);}
}
/// A variant of `when` that fallback to returning `null`
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? whenOrNull<TResult extends Object?>({TResult? Function( bool scan)?  start,TResult? Function()?  stop,TResult? Function( int link,  Uint8List data)?  send,TResult? Function( int link,  bool ban)?  disconnect,}) {final _that = this;
switch (_that) {
case FbBleCommand_Start() when start != null:
return start(_that.scan);case FbBleCommand_Stop() when stop != null:
return stop();case FbBleCommand_Send() when send != null:
return send(_that.link,_that.data);case FbBleCommand_Disconnect() when disconnect != null:
return disconnect(_that.link,_that.ban);case _:
  return null;

}
}

}

/// @nodoc


class FbBleCommand_Start extends FbBleCommand {
  const FbBleCommand_Start({required this.scan}): super._();
  

 final  bool scan;

/// Create a copy of FbBleCommand
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$FbBleCommand_StartCopyWith<FbBleCommand_Start> get copyWith => _$FbBleCommand_StartCopyWithImpl<FbBleCommand_Start>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is FbBleCommand_Start&&(identical(other.scan, scan) || other.scan == scan));
}


@override
int get hashCode {
    return Object.hash(runtimeType,scan);
}

@override
String toString() {
    return 'FbBleCommand.start(scan: $scan)';
}


}

/// @nodoc
abstract mixin class $FbBleCommand_StartCopyWith<$Res> implements $FbBleCommandCopyWith<$Res> {
  factory $FbBleCommand_StartCopyWith(FbBleCommand_Start value, $Res Function(FbBleCommand_Start) _then) = _$FbBleCommand_StartCopyWithImpl;
@useResult
$Res call({
 bool scan
});




}
/// @nodoc
class _$FbBleCommand_StartCopyWithImpl<$Res>
    implements $FbBleCommand_StartCopyWith<$Res> {
  _$FbBleCommand_StartCopyWithImpl(this._self, this._then);

  final FbBleCommand_Start _self;
  final $Res Function(FbBleCommand_Start) _then;

/// Create a copy of FbBleCommand
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? scan = null,}) {
  return _then(FbBleCommand_Start(
scan: null == scan ? _self.scan : scan // ignore: cast_nullable_to_non_nullable
as bool,
  ));
}


}

/// @nodoc


class FbBleCommand_Stop extends FbBleCommand {
  const FbBleCommand_Stop(): super._();
  






@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is FbBleCommand_Stop);
}


@override
int get hashCode => runtimeType.hashCode;

@override
String toString() {
    return 'FbBleCommand.stop()';
}


}




/// @nodoc


class FbBleCommand_Send extends FbBleCommand {
  const FbBleCommand_Send({required this.link, required this.data}): super._();
  

 final  int link;
 final  Uint8List data;

/// Create a copy of FbBleCommand
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$FbBleCommand_SendCopyWith<FbBleCommand_Send> get copyWith => _$FbBleCommand_SendCopyWithImpl<FbBleCommand_Send>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is FbBleCommand_Send&&(identical(other.link, link) || other.link == link)&&const DeepCollectionEquality().equals(other.data, data));
}


@override
int get hashCode {
    return Object.hash(runtimeType,link,const DeepCollectionEquality().hash(data));
}

@override
String toString() {
    return 'FbBleCommand.send(link: $link, data: $data)';
}


}

/// @nodoc
abstract mixin class $FbBleCommand_SendCopyWith<$Res> implements $FbBleCommandCopyWith<$Res> {
  factory $FbBleCommand_SendCopyWith(FbBleCommand_Send value, $Res Function(FbBleCommand_Send) _then) = _$FbBleCommand_SendCopyWithImpl;
@useResult
$Res call({
 int link, Uint8List data
});




}
/// @nodoc
class _$FbBleCommand_SendCopyWithImpl<$Res>
    implements $FbBleCommand_SendCopyWith<$Res> {
  _$FbBleCommand_SendCopyWithImpl(this._self, this._then);

  final FbBleCommand_Send _self;
  final $Res Function(FbBleCommand_Send) _then;

/// Create a copy of FbBleCommand
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? link = null,Object? data = null,}) {
  return _then(FbBleCommand_Send(
link: null == link ? _self.link : link // ignore: cast_nullable_to_non_nullable
as int,data: null == data ? _self.data : data // ignore: cast_nullable_to_non_nullable
as Uint8List,
  ));
}


}

/// @nodoc


class FbBleCommand_Disconnect extends FbBleCommand {
  const FbBleCommand_Disconnect({required this.link, required this.ban}): super._();
  

 final  int link;
 final  bool ban;

/// Create a copy of FbBleCommand
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$FbBleCommand_DisconnectCopyWith<FbBleCommand_Disconnect> get copyWith => _$FbBleCommand_DisconnectCopyWithImpl<FbBleCommand_Disconnect>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is FbBleCommand_Disconnect&&(identical(other.link, link) || other.link == link)&&(identical(other.ban, ban) || other.ban == ban));
}


@override
int get hashCode {
    return Object.hash(runtimeType,link,ban);
}

@override
String toString() {
    return 'FbBleCommand.disconnect(link: $link, ban: $ban)';
}


}

/// @nodoc
abstract mixin class $FbBleCommand_DisconnectCopyWith<$Res> implements $FbBleCommandCopyWith<$Res> {
  factory $FbBleCommand_DisconnectCopyWith(FbBleCommand_Disconnect value, $Res Function(FbBleCommand_Disconnect) _then) = _$FbBleCommand_DisconnectCopyWithImpl;
@useResult
$Res call({
 int link, bool ban
});




}
/// @nodoc
class _$FbBleCommand_DisconnectCopyWithImpl<$Res>
    implements $FbBleCommand_DisconnectCopyWith<$Res> {
  _$FbBleCommand_DisconnectCopyWithImpl(this._self, this._then);

  final FbBleCommand_Disconnect _self;
  final $Res Function(FbBleCommand_Disconnect) _then;

/// Create a copy of FbBleCommand
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? link = null,Object? ban = null,}) {
  return _then(FbBleCommand_Disconnect(
link: null == link ? _self.link : link // ignore: cast_nullable_to_non_nullable
as int,ban: null == ban ? _self.ban : ban // ignore: cast_nullable_to_non_nullable
as bool,
  ));
}


}

/// @nodoc
mixin _$FbEvent {





@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is FbEvent);
}


@override
int get hashCode => runtimeType.hashCode;

@override
String toString() {
    return 'FbEvent()';
}


}

/// @nodoc
class $FbEventCopyWith<$Res>  {
$FbEventCopyWith(FbEvent _, $Res Function(FbEvent) __);
}


/// Adds pattern-matching-related methods to [FbEvent].
extension FbEventPatterns on FbEvent {
/// A variant of `map` that fallback to returning `orElse`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeMap<TResult extends Object?>({TResult Function( FbEvent_Subscribed value)?  subscribed,TResult Function( FbEvent_TimelineChanged value)?  timelineChanged,TResult Function( FbEvent_CircleChanged value)?  circleChanged,TResult Function( FbEvent_SendPreparing value)?  sendPreparing,TResult Function( FbEvent_TransferProgress value)?  transferProgress,TResult Function( FbEvent_PeerState value)?  peerState,TResult Function( FbEvent_Paired value)?  paired,TResult Function( FbEvent_TicketSpent value)?  ticketSpent,TResult Function( FbEvent_PairingRequest value)?  pairingRequest,TResult Function( FbEvent_RelayConfirmNeeded value)?  relayConfirmNeeded,TResult Function( FbEvent_UploadProgress value)?  uploadProgress,TResult Function( FbEvent_Error value)?  error,TResult Function( FbEvent_StorageWarning value)?  storageWarning,TResult Function( FbEvent_Lagged value)?  lagged,required TResult orElse(),}){
final _that = this;
switch (_that) {
case FbEvent_Subscribed() when subscribed != null:
return subscribed(_that);case FbEvent_TimelineChanged() when timelineChanged != null:
return timelineChanged(_that);case FbEvent_CircleChanged() when circleChanged != null:
return circleChanged(_that);case FbEvent_SendPreparing() when sendPreparing != null:
return sendPreparing(_that);case FbEvent_TransferProgress() when transferProgress != null:
return transferProgress(_that);case FbEvent_PeerState() when peerState != null:
return peerState(_that);case FbEvent_Paired() when paired != null:
return paired(_that);case FbEvent_TicketSpent() when ticketSpent != null:
return ticketSpent(_that);case FbEvent_PairingRequest() when pairingRequest != null:
return pairingRequest(_that);case FbEvent_RelayConfirmNeeded() when relayConfirmNeeded != null:
return relayConfirmNeeded(_that);case FbEvent_UploadProgress() when uploadProgress != null:
return uploadProgress(_that);case FbEvent_Error() when error != null:
return error(_that);case FbEvent_StorageWarning() when storageWarning != null:
return storageWarning(_that);case FbEvent_Lagged() when lagged != null:
return lagged(_that);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// Callbacks receives the raw object, upcasted.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case final Subclass2 value:
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult map<TResult extends Object?>({required TResult Function( FbEvent_Subscribed value)  subscribed,required TResult Function( FbEvent_TimelineChanged value)  timelineChanged,required TResult Function( FbEvent_CircleChanged value)  circleChanged,required TResult Function( FbEvent_SendPreparing value)  sendPreparing,required TResult Function( FbEvent_TransferProgress value)  transferProgress,required TResult Function( FbEvent_PeerState value)  peerState,required TResult Function( FbEvent_Paired value)  paired,required TResult Function( FbEvent_TicketSpent value)  ticketSpent,required TResult Function( FbEvent_PairingRequest value)  pairingRequest,required TResult Function( FbEvent_RelayConfirmNeeded value)  relayConfirmNeeded,required TResult Function( FbEvent_UploadProgress value)  uploadProgress,required TResult Function( FbEvent_Error value)  error,required TResult Function( FbEvent_StorageWarning value)  storageWarning,required TResult Function( FbEvent_Lagged value)  lagged,}){
final _that = this;
switch (_that) {
case FbEvent_Subscribed():
return subscribed(_that);case FbEvent_TimelineChanged():
return timelineChanged(_that);case FbEvent_CircleChanged():
return circleChanged(_that);case FbEvent_SendPreparing():
return sendPreparing(_that);case FbEvent_TransferProgress():
return transferProgress(_that);case FbEvent_PeerState():
return peerState(_that);case FbEvent_Paired():
return paired(_that);case FbEvent_TicketSpent():
return ticketSpent(_that);case FbEvent_PairingRequest():
return pairingRequest(_that);case FbEvent_RelayConfirmNeeded():
return relayConfirmNeeded(_that);case FbEvent_UploadProgress():
return uploadProgress(_that);case FbEvent_Error():
return error(_that);case FbEvent_StorageWarning():
return storageWarning(_that);case FbEvent_Lagged():
return lagged(_that);}
}
/// A variant of `map` that fallback to returning `null`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? mapOrNull<TResult extends Object?>({TResult? Function( FbEvent_Subscribed value)?  subscribed,TResult? Function( FbEvent_TimelineChanged value)?  timelineChanged,TResult? Function( FbEvent_CircleChanged value)?  circleChanged,TResult? Function( FbEvent_SendPreparing value)?  sendPreparing,TResult? Function( FbEvent_TransferProgress value)?  transferProgress,TResult? Function( FbEvent_PeerState value)?  peerState,TResult? Function( FbEvent_Paired value)?  paired,TResult? Function( FbEvent_TicketSpent value)?  ticketSpent,TResult? Function( FbEvent_PairingRequest value)?  pairingRequest,TResult? Function( FbEvent_RelayConfirmNeeded value)?  relayConfirmNeeded,TResult? Function( FbEvent_UploadProgress value)?  uploadProgress,TResult? Function( FbEvent_Error value)?  error,TResult? Function( FbEvent_StorageWarning value)?  storageWarning,TResult? Function( FbEvent_Lagged value)?  lagged,}){
final _that = this;
switch (_that) {
case FbEvent_Subscribed() when subscribed != null:
return subscribed(_that);case FbEvent_TimelineChanged() when timelineChanged != null:
return timelineChanged(_that);case FbEvent_CircleChanged() when circleChanged != null:
return circleChanged(_that);case FbEvent_SendPreparing() when sendPreparing != null:
return sendPreparing(_that);case FbEvent_TransferProgress() when transferProgress != null:
return transferProgress(_that);case FbEvent_PeerState() when peerState != null:
return peerState(_that);case FbEvent_Paired() when paired != null:
return paired(_that);case FbEvent_TicketSpent() when ticketSpent != null:
return ticketSpent(_that);case FbEvent_PairingRequest() when pairingRequest != null:
return pairingRequest(_that);case FbEvent_RelayConfirmNeeded() when relayConfirmNeeded != null:
return relayConfirmNeeded(_that);case FbEvent_UploadProgress() when uploadProgress != null:
return uploadProgress(_that);case FbEvent_Error() when error != null:
return error(_that);case FbEvent_StorageWarning() when storageWarning != null:
return storageWarning(_that);case FbEvent_Lagged() when lagged != null:
return lagged(_that);case _:
  return null;

}
}
/// A variant of `when` that fallback to an `orElse` callback.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeWhen<TResult extends Object?>({TResult Function()?  subscribed,TResult Function( FbItemId? item)?  timelineChanged,TResult Function()?  circleChanged,TResult Function( PlatformInt64 sendId,  PlatformInt64 filesDone,  PlatformInt64 filesTotal,  PlatformInt64 bytesDone,  PlatformInt64 bytesTotal)?  sendPreparing,TResult Function( FbItemId item,  String state,  PlatformInt64 bytesDone,  PlatformInt64 total,  String path)?  transferProgress,TResult Function( String device,  String state)?  peerState,TResult Function( String device,  String name)?  paired,TResult Function( bool qr)?  ticketSpent,TResult Function( FbPairingRequest request)?  pairingRequest,TResult Function( FbItemId item,  PlatformInt64 size,  String path)?  relayConfirmNeeded,TResult Function( PlatformInt64 uploadId,  FbItemId item,  String peer,  String state,  PlatformInt64 bytesSent,  PlatformInt64 total,  String path)?  uploadProgress,TResult Function( String code,  String message,  FbItemId? item,  String? device)?  error,TResult Function( PlatformInt64 totalBytes,  PlatformInt64? volumeFree,  bool overLimit,  bool lowSpace)?  storageWarning,TResult Function( PlatformInt64 missed)?  lagged,required TResult orElse(),}) {final _that = this;
switch (_that) {
case FbEvent_Subscribed() when subscribed != null:
return subscribed();case FbEvent_TimelineChanged() when timelineChanged != null:
return timelineChanged(_that.item);case FbEvent_CircleChanged() when circleChanged != null:
return circleChanged();case FbEvent_SendPreparing() when sendPreparing != null:
return sendPreparing(_that.sendId,_that.filesDone,_that.filesTotal,_that.bytesDone,_that.bytesTotal);case FbEvent_TransferProgress() when transferProgress != null:
return transferProgress(_that.item,_that.state,_that.bytesDone,_that.total,_that.path);case FbEvent_PeerState() when peerState != null:
return peerState(_that.device,_that.state);case FbEvent_Paired() when paired != null:
return paired(_that.device,_that.name);case FbEvent_TicketSpent() when ticketSpent != null:
return ticketSpent(_that.qr);case FbEvent_PairingRequest() when pairingRequest != null:
return pairingRequest(_that.request);case FbEvent_RelayConfirmNeeded() when relayConfirmNeeded != null:
return relayConfirmNeeded(_that.item,_that.size,_that.path);case FbEvent_UploadProgress() when uploadProgress != null:
return uploadProgress(_that.uploadId,_that.item,_that.peer,_that.state,_that.bytesSent,_that.total,_that.path);case FbEvent_Error() when error != null:
return error(_that.code,_that.message,_that.item,_that.device);case FbEvent_StorageWarning() when storageWarning != null:
return storageWarning(_that.totalBytes,_that.volumeFree,_that.overLimit,_that.lowSpace);case FbEvent_Lagged() when lagged != null:
return lagged(_that.missed);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// As opposed to `map`, this offers destructuring.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case Subclass2(:final field2):
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult when<TResult extends Object?>({required TResult Function()  subscribed,required TResult Function( FbItemId? item)  timelineChanged,required TResult Function()  circleChanged,required TResult Function( PlatformInt64 sendId,  PlatformInt64 filesDone,  PlatformInt64 filesTotal,  PlatformInt64 bytesDone,  PlatformInt64 bytesTotal)  sendPreparing,required TResult Function( FbItemId item,  String state,  PlatformInt64 bytesDone,  PlatformInt64 total,  String path)  transferProgress,required TResult Function( String device,  String state)  peerState,required TResult Function( String device,  String name)  paired,required TResult Function( bool qr)  ticketSpent,required TResult Function( FbPairingRequest request)  pairingRequest,required TResult Function( FbItemId item,  PlatformInt64 size,  String path)  relayConfirmNeeded,required TResult Function( PlatformInt64 uploadId,  FbItemId item,  String peer,  String state,  PlatformInt64 bytesSent,  PlatformInt64 total,  String path)  uploadProgress,required TResult Function( String code,  String message,  FbItemId? item,  String? device)  error,required TResult Function( PlatformInt64 totalBytes,  PlatformInt64? volumeFree,  bool overLimit,  bool lowSpace)  storageWarning,required TResult Function( PlatformInt64 missed)  lagged,}) {final _that = this;
switch (_that) {
case FbEvent_Subscribed():
return subscribed();case FbEvent_TimelineChanged():
return timelineChanged(_that.item);case FbEvent_CircleChanged():
return circleChanged();case FbEvent_SendPreparing():
return sendPreparing(_that.sendId,_that.filesDone,_that.filesTotal,_that.bytesDone,_that.bytesTotal);case FbEvent_TransferProgress():
return transferProgress(_that.item,_that.state,_that.bytesDone,_that.total,_that.path);case FbEvent_PeerState():
return peerState(_that.device,_that.state);case FbEvent_Paired():
return paired(_that.device,_that.name);case FbEvent_TicketSpent():
return ticketSpent(_that.qr);case FbEvent_PairingRequest():
return pairingRequest(_that.request);case FbEvent_RelayConfirmNeeded():
return relayConfirmNeeded(_that.item,_that.size,_that.path);case FbEvent_UploadProgress():
return uploadProgress(_that.uploadId,_that.item,_that.peer,_that.state,_that.bytesSent,_that.total,_that.path);case FbEvent_Error():
return error(_that.code,_that.message,_that.item,_that.device);case FbEvent_StorageWarning():
return storageWarning(_that.totalBytes,_that.volumeFree,_that.overLimit,_that.lowSpace);case FbEvent_Lagged():
return lagged(_that.missed);}
}
/// A variant of `when` that fallback to returning `null`
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? whenOrNull<TResult extends Object?>({TResult? Function()?  subscribed,TResult? Function( FbItemId? item)?  timelineChanged,TResult? Function()?  circleChanged,TResult? Function( PlatformInt64 sendId,  PlatformInt64 filesDone,  PlatformInt64 filesTotal,  PlatformInt64 bytesDone,  PlatformInt64 bytesTotal)?  sendPreparing,TResult? Function( FbItemId item,  String state,  PlatformInt64 bytesDone,  PlatformInt64 total,  String path)?  transferProgress,TResult? Function( String device,  String state)?  peerState,TResult? Function( String device,  String name)?  paired,TResult? Function( bool qr)?  ticketSpent,TResult? Function( FbPairingRequest request)?  pairingRequest,TResult? Function( FbItemId item,  PlatformInt64 size,  String path)?  relayConfirmNeeded,TResult? Function( PlatformInt64 uploadId,  FbItemId item,  String peer,  String state,  PlatformInt64 bytesSent,  PlatformInt64 total,  String path)?  uploadProgress,TResult? Function( String code,  String message,  FbItemId? item,  String? device)?  error,TResult? Function( PlatformInt64 totalBytes,  PlatformInt64? volumeFree,  bool overLimit,  bool lowSpace)?  storageWarning,TResult? Function( PlatformInt64 missed)?  lagged,}) {final _that = this;
switch (_that) {
case FbEvent_Subscribed() when subscribed != null:
return subscribed();case FbEvent_TimelineChanged() when timelineChanged != null:
return timelineChanged(_that.item);case FbEvent_CircleChanged() when circleChanged != null:
return circleChanged();case FbEvent_SendPreparing() when sendPreparing != null:
return sendPreparing(_that.sendId,_that.filesDone,_that.filesTotal,_that.bytesDone,_that.bytesTotal);case FbEvent_TransferProgress() when transferProgress != null:
return transferProgress(_that.item,_that.state,_that.bytesDone,_that.total,_that.path);case FbEvent_PeerState() when peerState != null:
return peerState(_that.device,_that.state);case FbEvent_Paired() when paired != null:
return paired(_that.device,_that.name);case FbEvent_TicketSpent() when ticketSpent != null:
return ticketSpent(_that.qr);case FbEvent_PairingRequest() when pairingRequest != null:
return pairingRequest(_that.request);case FbEvent_RelayConfirmNeeded() when relayConfirmNeeded != null:
return relayConfirmNeeded(_that.item,_that.size,_that.path);case FbEvent_UploadProgress() when uploadProgress != null:
return uploadProgress(_that.uploadId,_that.item,_that.peer,_that.state,_that.bytesSent,_that.total,_that.path);case FbEvent_Error() when error != null:
return error(_that.code,_that.message,_that.item,_that.device);case FbEvent_StorageWarning() when storageWarning != null:
return storageWarning(_that.totalBytes,_that.volumeFree,_that.overLimit,_that.lowSpace);case FbEvent_Lagged() when lagged != null:
return lagged(_that.missed);case _:
  return null;

}
}

}

/// @nodoc


class FbEvent_Subscribed extends FbEvent {
  const FbEvent_Subscribed(): super._();
  






@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is FbEvent_Subscribed);
}


@override
int get hashCode => runtimeType.hashCode;

@override
String toString() {
    return 'FbEvent.subscribed()';
}


}




/// @nodoc


class FbEvent_TimelineChanged extends FbEvent {
  const FbEvent_TimelineChanged({this.item}): super._();
  

 final  FbItemId? item;

/// Create a copy of FbEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$FbEvent_TimelineChangedCopyWith<FbEvent_TimelineChanged> get copyWith => _$FbEvent_TimelineChangedCopyWithImpl<FbEvent_TimelineChanged>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is FbEvent_TimelineChanged&&(identical(other.item, item) || other.item == item));
}


@override
int get hashCode {
    return Object.hash(runtimeType,item);
}

@override
String toString() {
    return 'FbEvent.timelineChanged(item: $item)';
}


}

/// @nodoc
abstract mixin class $FbEvent_TimelineChangedCopyWith<$Res> implements $FbEventCopyWith<$Res> {
  factory $FbEvent_TimelineChangedCopyWith(FbEvent_TimelineChanged value, $Res Function(FbEvent_TimelineChanged) _then) = _$FbEvent_TimelineChangedCopyWithImpl;
@useResult
$Res call({
 FbItemId? item
});




}
/// @nodoc
class _$FbEvent_TimelineChangedCopyWithImpl<$Res>
    implements $FbEvent_TimelineChangedCopyWith<$Res> {
  _$FbEvent_TimelineChangedCopyWithImpl(this._self, this._then);

  final FbEvent_TimelineChanged _self;
  final $Res Function(FbEvent_TimelineChanged) _then;

/// Create a copy of FbEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? item = freezed,}) {
  return _then(FbEvent_TimelineChanged(
item: freezed == item ? _self.item : item // ignore: cast_nullable_to_non_nullable
as FbItemId?,
  ));
}


}

/// @nodoc


class FbEvent_CircleChanged extends FbEvent {
  const FbEvent_CircleChanged(): super._();
  






@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is FbEvent_CircleChanged);
}


@override
int get hashCode => runtimeType.hashCode;

@override
String toString() {
    return 'FbEvent.circleChanged()';
}


}




/// @nodoc


class FbEvent_SendPreparing extends FbEvent {
  const FbEvent_SendPreparing({required this.sendId, required this.filesDone, required this.filesTotal, required this.bytesDone, required this.bytesTotal}): super._();
  

 final  PlatformInt64 sendId;
 final  PlatformInt64 filesDone;
 final  PlatformInt64 filesTotal;
 final  PlatformInt64 bytesDone;
 final  PlatformInt64 bytesTotal;

/// Create a copy of FbEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$FbEvent_SendPreparingCopyWith<FbEvent_SendPreparing> get copyWith => _$FbEvent_SendPreparingCopyWithImpl<FbEvent_SendPreparing>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is FbEvent_SendPreparing&&(identical(other.sendId, sendId) || other.sendId == sendId)&&(identical(other.filesDone, filesDone) || other.filesDone == filesDone)&&(identical(other.filesTotal, filesTotal) || other.filesTotal == filesTotal)&&(identical(other.bytesDone, bytesDone) || other.bytesDone == bytesDone)&&(identical(other.bytesTotal, bytesTotal) || other.bytesTotal == bytesTotal));
}


@override
int get hashCode {
    return Object.hash(runtimeType,sendId,filesDone,filesTotal,bytesDone,bytesTotal);
}

@override
String toString() {
    return 'FbEvent.sendPreparing(sendId: $sendId, filesDone: $filesDone, filesTotal: $filesTotal, bytesDone: $bytesDone, bytesTotal: $bytesTotal)';
}


}

/// @nodoc
abstract mixin class $FbEvent_SendPreparingCopyWith<$Res> implements $FbEventCopyWith<$Res> {
  factory $FbEvent_SendPreparingCopyWith(FbEvent_SendPreparing value, $Res Function(FbEvent_SendPreparing) _then) = _$FbEvent_SendPreparingCopyWithImpl;
@useResult
$Res call({
 PlatformInt64 sendId, PlatformInt64 filesDone, PlatformInt64 filesTotal, PlatformInt64 bytesDone, PlatformInt64 bytesTotal
});




}
/// @nodoc
class _$FbEvent_SendPreparingCopyWithImpl<$Res>
    implements $FbEvent_SendPreparingCopyWith<$Res> {
  _$FbEvent_SendPreparingCopyWithImpl(this._self, this._then);

  final FbEvent_SendPreparing _self;
  final $Res Function(FbEvent_SendPreparing) _then;

/// Create a copy of FbEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? sendId = null,Object? filesDone = null,Object? filesTotal = null,Object? bytesDone = null,Object? bytesTotal = null,}) {
  return _then(FbEvent_SendPreparing(
sendId: null == sendId ? _self.sendId : sendId // ignore: cast_nullable_to_non_nullable
as PlatformInt64,filesDone: null == filesDone ? _self.filesDone : filesDone // ignore: cast_nullable_to_non_nullable
as PlatformInt64,filesTotal: null == filesTotal ? _self.filesTotal : filesTotal // ignore: cast_nullable_to_non_nullable
as PlatformInt64,bytesDone: null == bytesDone ? _self.bytesDone : bytesDone // ignore: cast_nullable_to_non_nullable
as PlatformInt64,bytesTotal: null == bytesTotal ? _self.bytesTotal : bytesTotal // ignore: cast_nullable_to_non_nullable
as PlatformInt64,
  ));
}


}

/// @nodoc


class FbEvent_TransferProgress extends FbEvent {
  const FbEvent_TransferProgress({required this.item, required this.state, required this.bytesDone, required this.total, required this.path}): super._();
  

 final  FbItemId item;
 final  String state;
 final  PlatformInt64 bytesDone;
 final  PlatformInt64 total;
 final  String path;

/// Create a copy of FbEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$FbEvent_TransferProgressCopyWith<FbEvent_TransferProgress> get copyWith => _$FbEvent_TransferProgressCopyWithImpl<FbEvent_TransferProgress>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is FbEvent_TransferProgress&&(identical(other.item, item) || other.item == item)&&(identical(other.state, state) || other.state == state)&&(identical(other.bytesDone, bytesDone) || other.bytesDone == bytesDone)&&(identical(other.total, total) || other.total == total)&&(identical(other.path, path) || other.path == path));
}


@override
int get hashCode {
    return Object.hash(runtimeType,item,state,bytesDone,total,path);
}

@override
String toString() {
    return 'FbEvent.transferProgress(item: $item, state: $state, bytesDone: $bytesDone, total: $total, path: $path)';
}


}

/// @nodoc
abstract mixin class $FbEvent_TransferProgressCopyWith<$Res> implements $FbEventCopyWith<$Res> {
  factory $FbEvent_TransferProgressCopyWith(FbEvent_TransferProgress value, $Res Function(FbEvent_TransferProgress) _then) = _$FbEvent_TransferProgressCopyWithImpl;
@useResult
$Res call({
 FbItemId item, String state, PlatformInt64 bytesDone, PlatformInt64 total, String path
});




}
/// @nodoc
class _$FbEvent_TransferProgressCopyWithImpl<$Res>
    implements $FbEvent_TransferProgressCopyWith<$Res> {
  _$FbEvent_TransferProgressCopyWithImpl(this._self, this._then);

  final FbEvent_TransferProgress _self;
  final $Res Function(FbEvent_TransferProgress) _then;

/// Create a copy of FbEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? item = null,Object? state = null,Object? bytesDone = null,Object? total = null,Object? path = null,}) {
  return _then(FbEvent_TransferProgress(
item: null == item ? _self.item : item // ignore: cast_nullable_to_non_nullable
as FbItemId,state: null == state ? _self.state : state // ignore: cast_nullable_to_non_nullable
as String,bytesDone: null == bytesDone ? _self.bytesDone : bytesDone // ignore: cast_nullable_to_non_nullable
as PlatformInt64,total: null == total ? _self.total : total // ignore: cast_nullable_to_non_nullable
as PlatformInt64,path: null == path ? _self.path : path // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}

/// @nodoc


class FbEvent_PeerState extends FbEvent {
  const FbEvent_PeerState({required this.device, required this.state}): super._();
  

 final  String device;
 final  String state;

/// Create a copy of FbEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$FbEvent_PeerStateCopyWith<FbEvent_PeerState> get copyWith => _$FbEvent_PeerStateCopyWithImpl<FbEvent_PeerState>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is FbEvent_PeerState&&(identical(other.device, device) || other.device == device)&&(identical(other.state, state) || other.state == state));
}


@override
int get hashCode {
    return Object.hash(runtimeType,device,state);
}

@override
String toString() {
    return 'FbEvent.peerState(device: $device, state: $state)';
}


}

/// @nodoc
abstract mixin class $FbEvent_PeerStateCopyWith<$Res> implements $FbEventCopyWith<$Res> {
  factory $FbEvent_PeerStateCopyWith(FbEvent_PeerState value, $Res Function(FbEvent_PeerState) _then) = _$FbEvent_PeerStateCopyWithImpl;
@useResult
$Res call({
 String device, String state
});




}
/// @nodoc
class _$FbEvent_PeerStateCopyWithImpl<$Res>
    implements $FbEvent_PeerStateCopyWith<$Res> {
  _$FbEvent_PeerStateCopyWithImpl(this._self, this._then);

  final FbEvent_PeerState _self;
  final $Res Function(FbEvent_PeerState) _then;

/// Create a copy of FbEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? device = null,Object? state = null,}) {
  return _then(FbEvent_PeerState(
device: null == device ? _self.device : device // ignore: cast_nullable_to_non_nullable
as String,state: null == state ? _self.state : state // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}

/// @nodoc


class FbEvent_Paired extends FbEvent {
  const FbEvent_Paired({required this.device, required this.name}): super._();
  

 final  String device;
 final  String name;

/// Create a copy of FbEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$FbEvent_PairedCopyWith<FbEvent_Paired> get copyWith => _$FbEvent_PairedCopyWithImpl<FbEvent_Paired>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is FbEvent_Paired&&(identical(other.device, device) || other.device == device)&&(identical(other.name, name) || other.name == name));
}


@override
int get hashCode {
    return Object.hash(runtimeType,device,name);
}

@override
String toString() {
    return 'FbEvent.paired(device: $device, name: $name)';
}


}

/// @nodoc
abstract mixin class $FbEvent_PairedCopyWith<$Res> implements $FbEventCopyWith<$Res> {
  factory $FbEvent_PairedCopyWith(FbEvent_Paired value, $Res Function(FbEvent_Paired) _then) = _$FbEvent_PairedCopyWithImpl;
@useResult
$Res call({
 String device, String name
});




}
/// @nodoc
class _$FbEvent_PairedCopyWithImpl<$Res>
    implements $FbEvent_PairedCopyWith<$Res> {
  _$FbEvent_PairedCopyWithImpl(this._self, this._then);

  final FbEvent_Paired _self;
  final $Res Function(FbEvent_Paired) _then;

/// Create a copy of FbEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? device = null,Object? name = null,}) {
  return _then(FbEvent_Paired(
device: null == device ? _self.device : device // ignore: cast_nullable_to_non_nullable
as String,name: null == name ? _self.name : name // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}

/// @nodoc


class FbEvent_TicketSpent extends FbEvent {
  const FbEvent_TicketSpent({required this.qr}): super._();
  

 final  bool qr;

/// Create a copy of FbEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$FbEvent_TicketSpentCopyWith<FbEvent_TicketSpent> get copyWith => _$FbEvent_TicketSpentCopyWithImpl<FbEvent_TicketSpent>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is FbEvent_TicketSpent&&(identical(other.qr, qr) || other.qr == qr));
}


@override
int get hashCode {
    return Object.hash(runtimeType,qr);
}

@override
String toString() {
    return 'FbEvent.ticketSpent(qr: $qr)';
}


}

/// @nodoc
abstract mixin class $FbEvent_TicketSpentCopyWith<$Res> implements $FbEventCopyWith<$Res> {
  factory $FbEvent_TicketSpentCopyWith(FbEvent_TicketSpent value, $Res Function(FbEvent_TicketSpent) _then) = _$FbEvent_TicketSpentCopyWithImpl;
@useResult
$Res call({
 bool qr
});




}
/// @nodoc
class _$FbEvent_TicketSpentCopyWithImpl<$Res>
    implements $FbEvent_TicketSpentCopyWith<$Res> {
  _$FbEvent_TicketSpentCopyWithImpl(this._self, this._then);

  final FbEvent_TicketSpent _self;
  final $Res Function(FbEvent_TicketSpent) _then;

/// Create a copy of FbEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? qr = null,}) {
  return _then(FbEvent_TicketSpent(
qr: null == qr ? _self.qr : qr // ignore: cast_nullable_to_non_nullable
as bool,
  ));
}


}

/// @nodoc


class FbEvent_PairingRequest extends FbEvent {
  const FbEvent_PairingRequest({required this.request}): super._();
  

 final  FbPairingRequest request;

/// Create a copy of FbEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$FbEvent_PairingRequestCopyWith<FbEvent_PairingRequest> get copyWith => _$FbEvent_PairingRequestCopyWithImpl<FbEvent_PairingRequest>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is FbEvent_PairingRequest&&(identical(other.request, request) || other.request == request));
}


@override
int get hashCode {
    return Object.hash(runtimeType,request);
}

@override
String toString() {
    return 'FbEvent.pairingRequest(request: $request)';
}


}

/// @nodoc
abstract mixin class $FbEvent_PairingRequestCopyWith<$Res> implements $FbEventCopyWith<$Res> {
  factory $FbEvent_PairingRequestCopyWith(FbEvent_PairingRequest value, $Res Function(FbEvent_PairingRequest) _then) = _$FbEvent_PairingRequestCopyWithImpl;
@useResult
$Res call({
 FbPairingRequest request
});




}
/// @nodoc
class _$FbEvent_PairingRequestCopyWithImpl<$Res>
    implements $FbEvent_PairingRequestCopyWith<$Res> {
  _$FbEvent_PairingRequestCopyWithImpl(this._self, this._then);

  final FbEvent_PairingRequest _self;
  final $Res Function(FbEvent_PairingRequest) _then;

/// Create a copy of FbEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? request = null,}) {
  return _then(FbEvent_PairingRequest(
request: null == request ? _self.request : request // ignore: cast_nullable_to_non_nullable
as FbPairingRequest,
  ));
}


}

/// @nodoc


class FbEvent_RelayConfirmNeeded extends FbEvent {
  const FbEvent_RelayConfirmNeeded({required this.item, required this.size, required this.path}): super._();
  

 final  FbItemId item;
 final  PlatformInt64 size;
/// The slow line the file would use: `relay` / `bluetooth`.
 final  String path;

/// Create a copy of FbEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$FbEvent_RelayConfirmNeededCopyWith<FbEvent_RelayConfirmNeeded> get copyWith => _$FbEvent_RelayConfirmNeededCopyWithImpl<FbEvent_RelayConfirmNeeded>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is FbEvent_RelayConfirmNeeded&&(identical(other.item, item) || other.item == item)&&(identical(other.size, size) || other.size == size)&&(identical(other.path, path) || other.path == path));
}


@override
int get hashCode {
    return Object.hash(runtimeType,item,size,path);
}

@override
String toString() {
    return 'FbEvent.relayConfirmNeeded(item: $item, size: $size, path: $path)';
}


}

/// @nodoc
abstract mixin class $FbEvent_RelayConfirmNeededCopyWith<$Res> implements $FbEventCopyWith<$Res> {
  factory $FbEvent_RelayConfirmNeededCopyWith(FbEvent_RelayConfirmNeeded value, $Res Function(FbEvent_RelayConfirmNeeded) _then) = _$FbEvent_RelayConfirmNeededCopyWithImpl;
@useResult
$Res call({
 FbItemId item, PlatformInt64 size, String path
});




}
/// @nodoc
class _$FbEvent_RelayConfirmNeededCopyWithImpl<$Res>
    implements $FbEvent_RelayConfirmNeededCopyWith<$Res> {
  _$FbEvent_RelayConfirmNeededCopyWithImpl(this._self, this._then);

  final FbEvent_RelayConfirmNeeded _self;
  final $Res Function(FbEvent_RelayConfirmNeeded) _then;

/// Create a copy of FbEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? item = null,Object? size = null,Object? path = null,}) {
  return _then(FbEvent_RelayConfirmNeeded(
item: null == item ? _self.item : item // ignore: cast_nullable_to_non_nullable
as FbItemId,size: null == size ? _self.size : size // ignore: cast_nullable_to_non_nullable
as PlatformInt64,path: null == path ? _self.path : path // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}

/// @nodoc


class FbEvent_UploadProgress extends FbEvent {
  const FbEvent_UploadProgress({required this.uploadId, required this.item, required this.peer, required this.state, required this.bytesSent, required this.total, required this.path}): super._();
  

 final  PlatformInt64 uploadId;
 final  FbItemId item;
 final  String peer;
 final  String state;
 final  PlatformInt64 bytesSent;
 final  PlatformInt64 total;
 final  String path;

/// Create a copy of FbEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$FbEvent_UploadProgressCopyWith<FbEvent_UploadProgress> get copyWith => _$FbEvent_UploadProgressCopyWithImpl<FbEvent_UploadProgress>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is FbEvent_UploadProgress&&(identical(other.uploadId, uploadId) || other.uploadId == uploadId)&&(identical(other.item, item) || other.item == item)&&(identical(other.peer, peer) || other.peer == peer)&&(identical(other.state, state) || other.state == state)&&(identical(other.bytesSent, bytesSent) || other.bytesSent == bytesSent)&&(identical(other.total, total) || other.total == total)&&(identical(other.path, path) || other.path == path));
}


@override
int get hashCode {
    return Object.hash(runtimeType,uploadId,item,peer,state,bytesSent,total,path);
}

@override
String toString() {
    return 'FbEvent.uploadProgress(uploadId: $uploadId, item: $item, peer: $peer, state: $state, bytesSent: $bytesSent, total: $total, path: $path)';
}


}

/// @nodoc
abstract mixin class $FbEvent_UploadProgressCopyWith<$Res> implements $FbEventCopyWith<$Res> {
  factory $FbEvent_UploadProgressCopyWith(FbEvent_UploadProgress value, $Res Function(FbEvent_UploadProgress) _then) = _$FbEvent_UploadProgressCopyWithImpl;
@useResult
$Res call({
 PlatformInt64 uploadId, FbItemId item, String peer, String state, PlatformInt64 bytesSent, PlatformInt64 total, String path
});




}
/// @nodoc
class _$FbEvent_UploadProgressCopyWithImpl<$Res>
    implements $FbEvent_UploadProgressCopyWith<$Res> {
  _$FbEvent_UploadProgressCopyWithImpl(this._self, this._then);

  final FbEvent_UploadProgress _self;
  final $Res Function(FbEvent_UploadProgress) _then;

/// Create a copy of FbEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? uploadId = null,Object? item = null,Object? peer = null,Object? state = null,Object? bytesSent = null,Object? total = null,Object? path = null,}) {
  return _then(FbEvent_UploadProgress(
uploadId: null == uploadId ? _self.uploadId : uploadId // ignore: cast_nullable_to_non_nullable
as PlatformInt64,item: null == item ? _self.item : item // ignore: cast_nullable_to_non_nullable
as FbItemId,peer: null == peer ? _self.peer : peer // ignore: cast_nullable_to_non_nullable
as String,state: null == state ? _self.state : state // ignore: cast_nullable_to_non_nullable
as String,bytesSent: null == bytesSent ? _self.bytesSent : bytesSent // ignore: cast_nullable_to_non_nullable
as PlatformInt64,total: null == total ? _self.total : total // ignore: cast_nullable_to_non_nullable
as PlatformInt64,path: null == path ? _self.path : path // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}

/// @nodoc


class FbEvent_Error extends FbEvent {
  const FbEvent_Error({required this.code, required this.message, this.item, this.device}): super._();
  

 final  String code;
 final  String message;
 final  FbItemId? item;
/// The device it is about (the recipient for mailbox errors).
 final  String? device;

/// Create a copy of FbEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$FbEvent_ErrorCopyWith<FbEvent_Error> get copyWith => _$FbEvent_ErrorCopyWithImpl<FbEvent_Error>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is FbEvent_Error&&(identical(other.code, code) || other.code == code)&&(identical(other.message, message) || other.message == message)&&(identical(other.item, item) || other.item == item)&&(identical(other.device, device) || other.device == device));
}


@override
int get hashCode {
    return Object.hash(runtimeType,code,message,item,device);
}

@override
String toString() {
    return 'FbEvent.error(code: $code, message: $message, item: $item, device: $device)';
}


}

/// @nodoc
abstract mixin class $FbEvent_ErrorCopyWith<$Res> implements $FbEventCopyWith<$Res> {
  factory $FbEvent_ErrorCopyWith(FbEvent_Error value, $Res Function(FbEvent_Error) _then) = _$FbEvent_ErrorCopyWithImpl;
@useResult
$Res call({
 String code, String message, FbItemId? item, String? device
});




}
/// @nodoc
class _$FbEvent_ErrorCopyWithImpl<$Res>
    implements $FbEvent_ErrorCopyWith<$Res> {
  _$FbEvent_ErrorCopyWithImpl(this._self, this._then);

  final FbEvent_Error _self;
  final $Res Function(FbEvent_Error) _then;

/// Create a copy of FbEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? code = null,Object? message = null,Object? item = freezed,Object? device = freezed,}) {
  return _then(FbEvent_Error(
code: null == code ? _self.code : code // ignore: cast_nullable_to_non_nullable
as String,message: null == message ? _self.message : message // ignore: cast_nullable_to_non_nullable
as String,item: freezed == item ? _self.item : item // ignore: cast_nullable_to_non_nullable
as FbItemId?,device: freezed == device ? _self.device : device // ignore: cast_nullable_to_non_nullable
as String?,
  ));
}


}

/// @nodoc


class FbEvent_StorageWarning extends FbEvent {
  const FbEvent_StorageWarning({required this.totalBytes, this.volumeFree, required this.overLimit, required this.lowSpace}): super._();
  

 final  PlatformInt64 totalBytes;
 final  PlatformInt64? volumeFree;
 final  bool overLimit;
 final  bool lowSpace;

/// Create a copy of FbEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$FbEvent_StorageWarningCopyWith<FbEvent_StorageWarning> get copyWith => _$FbEvent_StorageWarningCopyWithImpl<FbEvent_StorageWarning>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is FbEvent_StorageWarning&&(identical(other.totalBytes, totalBytes) || other.totalBytes == totalBytes)&&(identical(other.volumeFree, volumeFree) || other.volumeFree == volumeFree)&&(identical(other.overLimit, overLimit) || other.overLimit == overLimit)&&(identical(other.lowSpace, lowSpace) || other.lowSpace == lowSpace));
}


@override
int get hashCode {
    return Object.hash(runtimeType,totalBytes,volumeFree,overLimit,lowSpace);
}

@override
String toString() {
    return 'FbEvent.storageWarning(totalBytes: $totalBytes, volumeFree: $volumeFree, overLimit: $overLimit, lowSpace: $lowSpace)';
}


}

/// @nodoc
abstract mixin class $FbEvent_StorageWarningCopyWith<$Res> implements $FbEventCopyWith<$Res> {
  factory $FbEvent_StorageWarningCopyWith(FbEvent_StorageWarning value, $Res Function(FbEvent_StorageWarning) _then) = _$FbEvent_StorageWarningCopyWithImpl;
@useResult
$Res call({
 PlatformInt64 totalBytes, PlatformInt64? volumeFree, bool overLimit, bool lowSpace
});




}
/// @nodoc
class _$FbEvent_StorageWarningCopyWithImpl<$Res>
    implements $FbEvent_StorageWarningCopyWith<$Res> {
  _$FbEvent_StorageWarningCopyWithImpl(this._self, this._then);

  final FbEvent_StorageWarning _self;
  final $Res Function(FbEvent_StorageWarning) _then;

/// Create a copy of FbEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? totalBytes = null,Object? volumeFree = freezed,Object? overLimit = null,Object? lowSpace = null,}) {
  return _then(FbEvent_StorageWarning(
totalBytes: null == totalBytes ? _self.totalBytes : totalBytes // ignore: cast_nullable_to_non_nullable
as PlatformInt64,volumeFree: freezed == volumeFree ? _self.volumeFree : volumeFree // ignore: cast_nullable_to_non_nullable
as PlatformInt64?,overLimit: null == overLimit ? _self.overLimit : overLimit // ignore: cast_nullable_to_non_nullable
as bool,lowSpace: null == lowSpace ? _self.lowSpace : lowSpace // ignore: cast_nullable_to_non_nullable
as bool,
  ));
}


}

/// @nodoc


class FbEvent_Lagged extends FbEvent {
  const FbEvent_Lagged({required this.missed}): super._();
  

 final  PlatformInt64 missed;

/// Create a copy of FbEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$FbEvent_LaggedCopyWith<FbEvent_Lagged> get copyWith => _$FbEvent_LaggedCopyWithImpl<FbEvent_Lagged>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is FbEvent_Lagged&&(identical(other.missed, missed) || other.missed == missed));
}


@override
int get hashCode {
    return Object.hash(runtimeType,missed);
}

@override
String toString() {
    return 'FbEvent.lagged(missed: $missed)';
}


}

/// @nodoc
abstract mixin class $FbEvent_LaggedCopyWith<$Res> implements $FbEventCopyWith<$Res> {
  factory $FbEvent_LaggedCopyWith(FbEvent_Lagged value, $Res Function(FbEvent_Lagged) _then) = _$FbEvent_LaggedCopyWithImpl;
@useResult
$Res call({
 PlatformInt64 missed
});




}
/// @nodoc
class _$FbEvent_LaggedCopyWithImpl<$Res>
    implements $FbEvent_LaggedCopyWith<$Res> {
  _$FbEvent_LaggedCopyWithImpl(this._self, this._then);

  final FbEvent_Lagged _self;
  final $Res Function(FbEvent_Lagged) _then;

/// Create a copy of FbEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? missed = null,}) {
  return _then(FbEvent_Lagged(
missed: null == missed ? _self.missed : missed // ignore: cast_nullable_to_non_nullable
as PlatformInt64,
  ));
}


}

/// @nodoc
mixin _$FbScope {





@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is FbScope);
}


@override
int get hashCode => runtimeType.hashCode;

@override
String toString() {
    return 'FbScope()';
}


}

/// @nodoc
class $FbScopeCopyWith<$Res>  {
$FbScopeCopyWith(FbScope _, $Res Function(FbScope) __);
}


/// Adds pattern-matching-related methods to [FbScope].
extension FbScopePatterns on FbScope {
/// A variant of `map` that fallback to returning `orElse`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeMap<TResult extends Object?>({TResult Function( FbScope_Everything value)?  everything,TResult Function( FbScope_All value)?  all,TResult Function( FbScope_With value)?  with_,required TResult orElse(),}){
final _that = this;
switch (_that) {
case FbScope_Everything() when everything != null:
return everything(_that);case FbScope_All() when all != null:
return all(_that);case FbScope_With() when with_ != null:
return with_(_that);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// Callbacks receives the raw object, upcasted.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case final Subclass2 value:
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult map<TResult extends Object?>({required TResult Function( FbScope_Everything value)  everything,required TResult Function( FbScope_All value)  all,required TResult Function( FbScope_With value)  with_,}){
final _that = this;
switch (_that) {
case FbScope_Everything():
return everything(_that);case FbScope_All():
return all(_that);case FbScope_With():
return with_(_that);}
}
/// A variant of `map` that fallback to returning `null`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? mapOrNull<TResult extends Object?>({TResult? Function( FbScope_Everything value)?  everything,TResult? Function( FbScope_All value)?  all,TResult? Function( FbScope_With value)?  with_,}){
final _that = this;
switch (_that) {
case FbScope_Everything() when everything != null:
return everything(_that);case FbScope_All() when all != null:
return all(_that);case FbScope_With() when with_ != null:
return with_(_that);case _:
  return null;

}
}
/// A variant of `when` that fallback to an `orElse` callback.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeWhen<TResult extends Object?>({TResult Function()?  everything,TResult Function()?  all,TResult Function( String device)?  with_,required TResult orElse(),}) {final _that = this;
switch (_that) {
case FbScope_Everything() when everything != null:
return everything();case FbScope_All() when all != null:
return all();case FbScope_With() when with_ != null:
return with_(_that.device);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// As opposed to `map`, this offers destructuring.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case Subclass2(:final field2):
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult when<TResult extends Object?>({required TResult Function()  everything,required TResult Function()  all,required TResult Function( String device)  with_,}) {final _that = this;
switch (_that) {
case FbScope_Everything():
return everything();case FbScope_All():
return all();case FbScope_With():
return with_(_that.device);}
}
/// A variant of `when` that fallback to returning `null`
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? whenOrNull<TResult extends Object?>({TResult? Function()?  everything,TResult? Function()?  all,TResult? Function( String device)?  with_,}) {final _that = this;
switch (_that) {
case FbScope_Everything() when everything != null:
return everything();case FbScope_All() when all != null:
return all();case FbScope_With() when with_ != null:
return with_(_that.device);case _:
  return null;

}
}

}

/// @nodoc


class FbScope_Everything extends FbScope {
  const FbScope_Everything(): super._();
  






@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is FbScope_Everything);
}


@override
int get hashCode => runtimeType.hashCode;

@override
String toString() {
    return 'FbScope.everything()';
}


}




/// @nodoc


class FbScope_All extends FbScope {
  const FbScope_All(): super._();
  






@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is FbScope_All);
}


@override
int get hashCode => runtimeType.hashCode;

@override
String toString() {
    return 'FbScope.all()';
}


}




/// @nodoc


class FbScope_With extends FbScope {
  const FbScope_With({required this.device}): super._();
  

 final  String device;

/// Create a copy of FbScope
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$FbScope_WithCopyWith<FbScope_With> get copyWith => _$FbScope_WithCopyWithImpl<FbScope_With>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is FbScope_With&&(identical(other.device, device) || other.device == device));
}


@override
int get hashCode {
    return Object.hash(runtimeType,device);
}

@override
String toString() {
    return 'FbScope.with_(device: $device)';
}


}

/// @nodoc
abstract mixin class $FbScope_WithCopyWith<$Res> implements $FbScopeCopyWith<$Res> {
  factory $FbScope_WithCopyWith(FbScope_With value, $Res Function(FbScope_With) _then) = _$FbScope_WithCopyWithImpl;
@useResult
$Res call({
 String device
});




}
/// @nodoc
class _$FbScope_WithCopyWithImpl<$Res>
    implements $FbScope_WithCopyWith<$Res> {
  _$FbScope_WithCopyWithImpl(this._self, this._then);

  final FbScope_With _self;
  final $Res Function(FbScope_With) _then;

/// Create a copy of FbScope
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? device = null,}) {
  return _then(FbScope_With(
device: null == device ? _self.device : device // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}

/// @nodoc
mixin _$FbSendTo {





@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is FbSendTo);
}


@override
int get hashCode => runtimeType.hashCode;

@override
String toString() {
    return 'FbSendTo()';
}


}

/// @nodoc
class $FbSendToCopyWith<$Res>  {
$FbSendToCopyWith(FbSendTo _, $Res Function(FbSendTo) __);
}


/// Adds pattern-matching-related methods to [FbSendTo].
extension FbSendToPatterns on FbSendTo {
/// A variant of `map` that fallback to returning `orElse`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeMap<TResult extends Object?>({TResult Function( FbSendTo_All value)?  all,TResult Function( FbSendTo_Devices value)?  devices,required TResult orElse(),}){
final _that = this;
switch (_that) {
case FbSendTo_All() when all != null:
return all(_that);case FbSendTo_Devices() when devices != null:
return devices(_that);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// Callbacks receives the raw object, upcasted.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case final Subclass2 value:
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult map<TResult extends Object?>({required TResult Function( FbSendTo_All value)  all,required TResult Function( FbSendTo_Devices value)  devices,}){
final _that = this;
switch (_that) {
case FbSendTo_All():
return all(_that);case FbSendTo_Devices():
return devices(_that);}
}
/// A variant of `map` that fallback to returning `null`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? mapOrNull<TResult extends Object?>({TResult? Function( FbSendTo_All value)?  all,TResult? Function( FbSendTo_Devices value)?  devices,}){
final _that = this;
switch (_that) {
case FbSendTo_All() when all != null:
return all(_that);case FbSendTo_Devices() when devices != null:
return devices(_that);case _:
  return null;

}
}
/// A variant of `when` that fallback to an `orElse` callback.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeWhen<TResult extends Object?>({TResult Function()?  all,TResult Function( List<String> devices)?  devices,required TResult orElse(),}) {final _that = this;
switch (_that) {
case FbSendTo_All() when all != null:
return all();case FbSendTo_Devices() when devices != null:
return devices(_that.devices);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// As opposed to `map`, this offers destructuring.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case Subclass2(:final field2):
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult when<TResult extends Object?>({required TResult Function()  all,required TResult Function( List<String> devices)  devices,}) {final _that = this;
switch (_that) {
case FbSendTo_All():
return all();case FbSendTo_Devices():
return devices(_that.devices);}
}
/// A variant of `when` that fallback to returning `null`
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? whenOrNull<TResult extends Object?>({TResult? Function()?  all,TResult? Function( List<String> devices)?  devices,}) {final _that = this;
switch (_that) {
case FbSendTo_All() when all != null:
return all();case FbSendTo_Devices() when devices != null:
return devices(_that.devices);case _:
  return null;

}
}

}

/// @nodoc


class FbSendTo_All extends FbSendTo {
  const FbSendTo_All(): super._();
  






@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is FbSendTo_All);
}


@override
int get hashCode => runtimeType.hashCode;

@override
String toString() {
    return 'FbSendTo.all()';
}


}




/// @nodoc


class FbSendTo_Devices extends FbSendTo {
  const FbSendTo_Devices({required  List<String> devices}): _devices = devices,super._();
  

 final  List<String> _devices;
 List<String> get devices {
  if (_devices is EqualUnmodifiableListView) return _devices;
  // ignore: implicit_dynamic_type
  return EqualUnmodifiableListView(_devices);
}


/// Create a copy of FbSendTo
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$FbSendTo_DevicesCopyWith<FbSendTo_Devices> get copyWith => _$FbSendTo_DevicesCopyWithImpl<FbSendTo_Devices>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is FbSendTo_Devices&&const DeepCollectionEquality().equals(other.devices, _devices));
}


@override
int get hashCode {
    return Object.hash(runtimeType,const DeepCollectionEquality().hash(_devices));
}

@override
String toString() {
    return 'FbSendTo.devices(devices: $devices)';
}


}

/// @nodoc
abstract mixin class $FbSendTo_DevicesCopyWith<$Res> implements $FbSendToCopyWith<$Res> {
  factory $FbSendTo_DevicesCopyWith(FbSendTo_Devices value, $Res Function(FbSendTo_Devices) _then) = _$FbSendTo_DevicesCopyWithImpl;
@useResult
$Res call({
 List<String> devices
});




}
/// @nodoc
class _$FbSendTo_DevicesCopyWithImpl<$Res>
    implements $FbSendTo_DevicesCopyWith<$Res> {
  _$FbSendTo_DevicesCopyWithImpl(this._self, this._then);

  final FbSendTo_Devices _self;
  final $Res Function(FbSendTo_Devices) _then;

/// Create a copy of FbSendTo
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? devices = null,}) {
  return _then(FbSendTo_Devices(
devices: null == devices ? _self._devices : devices // ignore: cast_nullable_to_non_nullable
as List<String>,
  ));
}


}

/// @nodoc
mixin _$FbWifiLinkCommand {





@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is FbWifiLinkCommand);
}


@override
int get hashCode => runtimeType.hashCode;

@override
String toString() {
    return 'FbWifiLinkCommand()';
}


}

/// @nodoc
class $FbWifiLinkCommandCopyWith<$Res>  {
$FbWifiLinkCommandCopyWith(FbWifiLinkCommand _, $Res Function(FbWifiLinkCommand) __);
}


/// Adds pattern-matching-related methods to [FbWifiLinkCommand].
extension FbWifiLinkCommandPatterns on FbWifiLinkCommand {
/// A variant of `map` that fallback to returning `orElse`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeMap<TResult extends Object?>({TResult Function( FbWifiLinkCommand_Host value)?  host,TResult Function( FbWifiLinkCommand_Join value)?  join,TResult Function( FbWifiLinkCommand_Stop value)?  stop,required TResult orElse(),}){
final _that = this;
switch (_that) {
case FbWifiLinkCommand_Host() when host != null:
return host(_that);case FbWifiLinkCommand_Join() when join != null:
return join(_that);case FbWifiLinkCommand_Stop() when stop != null:
return stop(_that);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// Callbacks receives the raw object, upcasted.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case final Subclass2 value:
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult map<TResult extends Object?>({required TResult Function( FbWifiLinkCommand_Host value)  host,required TResult Function( FbWifiLinkCommand_Join value)  join,required TResult Function( FbWifiLinkCommand_Stop value)  stop,}){
final _that = this;
switch (_that) {
case FbWifiLinkCommand_Host():
return host(_that);case FbWifiLinkCommand_Join():
return join(_that);case FbWifiLinkCommand_Stop():
return stop(_that);}
}
/// A variant of `map` that fallback to returning `null`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? mapOrNull<TResult extends Object?>({TResult? Function( FbWifiLinkCommand_Host value)?  host,TResult? Function( FbWifiLinkCommand_Join value)?  join,TResult? Function( FbWifiLinkCommand_Stop value)?  stop,}){
final _that = this;
switch (_that) {
case FbWifiLinkCommand_Host() when host != null:
return host(_that);case FbWifiLinkCommand_Join() when join != null:
return join(_that);case FbWifiLinkCommand_Stop() when stop != null:
return stop(_that);case _:
  return null;

}
}
/// A variant of `when` that fallback to an `orElse` callback.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeWhen<TResult extends Object?>({TResult Function( String ssid,  String passphrase)?  host,TResult Function( String ssid,  String passphrase)?  join,TResult Function()?  stop,required TResult orElse(),}) {final _that = this;
switch (_that) {
case FbWifiLinkCommand_Host() when host != null:
return host(_that.ssid,_that.passphrase);case FbWifiLinkCommand_Join() when join != null:
return join(_that.ssid,_that.passphrase);case FbWifiLinkCommand_Stop() when stop != null:
return stop();case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// As opposed to `map`, this offers destructuring.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case Subclass2(:final field2):
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult when<TResult extends Object?>({required TResult Function( String ssid,  String passphrase)  host,required TResult Function( String ssid,  String passphrase)  join,required TResult Function()  stop,}) {final _that = this;
switch (_that) {
case FbWifiLinkCommand_Host():
return host(_that.ssid,_that.passphrase);case FbWifiLinkCommand_Join():
return join(_that.ssid,_that.passphrase);case FbWifiLinkCommand_Stop():
return stop();}
}
/// A variant of `when` that fallback to returning `null`
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? whenOrNull<TResult extends Object?>({TResult? Function( String ssid,  String passphrase)?  host,TResult? Function( String ssid,  String passphrase)?  join,TResult? Function()?  stop,}) {final _that = this;
switch (_that) {
case FbWifiLinkCommand_Host() when host != null:
return host(_that.ssid,_that.passphrase);case FbWifiLinkCommand_Join() when join != null:
return join(_that.ssid,_that.passphrase);case FbWifiLinkCommand_Stop() when stop != null:
return stop();case _:
  return null;

}
}

}

/// @nodoc


class FbWifiLinkCommand_Host extends FbWifiLinkCommand {
  const FbWifiLinkCommand_Host({required this.ssid, required this.passphrase}): super._();
  

 final  String ssid;
 final  String passphrase;

/// Create a copy of FbWifiLinkCommand
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$FbWifiLinkCommand_HostCopyWith<FbWifiLinkCommand_Host> get copyWith => _$FbWifiLinkCommand_HostCopyWithImpl<FbWifiLinkCommand_Host>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is FbWifiLinkCommand_Host&&(identical(other.ssid, ssid) || other.ssid == ssid)&&(identical(other.passphrase, passphrase) || other.passphrase == passphrase));
}


@override
int get hashCode {
    return Object.hash(runtimeType,ssid,passphrase);
}

@override
String toString() {
    return 'FbWifiLinkCommand.host(ssid: $ssid, passphrase: $passphrase)';
}


}

/// @nodoc
abstract mixin class $FbWifiLinkCommand_HostCopyWith<$Res> implements $FbWifiLinkCommandCopyWith<$Res> {
  factory $FbWifiLinkCommand_HostCopyWith(FbWifiLinkCommand_Host value, $Res Function(FbWifiLinkCommand_Host) _then) = _$FbWifiLinkCommand_HostCopyWithImpl;
@useResult
$Res call({
 String ssid, String passphrase
});




}
/// @nodoc
class _$FbWifiLinkCommand_HostCopyWithImpl<$Res>
    implements $FbWifiLinkCommand_HostCopyWith<$Res> {
  _$FbWifiLinkCommand_HostCopyWithImpl(this._self, this._then);

  final FbWifiLinkCommand_Host _self;
  final $Res Function(FbWifiLinkCommand_Host) _then;

/// Create a copy of FbWifiLinkCommand
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? ssid = null,Object? passphrase = null,}) {
  return _then(FbWifiLinkCommand_Host(
ssid: null == ssid ? _self.ssid : ssid // ignore: cast_nullable_to_non_nullable
as String,passphrase: null == passphrase ? _self.passphrase : passphrase // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}

/// @nodoc


class FbWifiLinkCommand_Join extends FbWifiLinkCommand {
  const FbWifiLinkCommand_Join({required this.ssid, required this.passphrase}): super._();
  

 final  String ssid;
 final  String passphrase;

/// Create a copy of FbWifiLinkCommand
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$FbWifiLinkCommand_JoinCopyWith<FbWifiLinkCommand_Join> get copyWith => _$FbWifiLinkCommand_JoinCopyWithImpl<FbWifiLinkCommand_Join>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is FbWifiLinkCommand_Join&&(identical(other.ssid, ssid) || other.ssid == ssid)&&(identical(other.passphrase, passphrase) || other.passphrase == passphrase));
}


@override
int get hashCode {
    return Object.hash(runtimeType,ssid,passphrase);
}

@override
String toString() {
    return 'FbWifiLinkCommand.join(ssid: $ssid, passphrase: $passphrase)';
}


}

/// @nodoc
abstract mixin class $FbWifiLinkCommand_JoinCopyWith<$Res> implements $FbWifiLinkCommandCopyWith<$Res> {
  factory $FbWifiLinkCommand_JoinCopyWith(FbWifiLinkCommand_Join value, $Res Function(FbWifiLinkCommand_Join) _then) = _$FbWifiLinkCommand_JoinCopyWithImpl;
@useResult
$Res call({
 String ssid, String passphrase
});




}
/// @nodoc
class _$FbWifiLinkCommand_JoinCopyWithImpl<$Res>
    implements $FbWifiLinkCommand_JoinCopyWith<$Res> {
  _$FbWifiLinkCommand_JoinCopyWithImpl(this._self, this._then);

  final FbWifiLinkCommand_Join _self;
  final $Res Function(FbWifiLinkCommand_Join) _then;

/// Create a copy of FbWifiLinkCommand
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? ssid = null,Object? passphrase = null,}) {
  return _then(FbWifiLinkCommand_Join(
ssid: null == ssid ? _self.ssid : ssid // ignore: cast_nullable_to_non_nullable
as String,passphrase: null == passphrase ? _self.passphrase : passphrase // ignore: cast_nullable_to_non_nullable
as String,
  ));
}


}

/// @nodoc


class FbWifiLinkCommand_Stop extends FbWifiLinkCommand {
  const FbWifiLinkCommand_Stop(): super._();
  






@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is FbWifiLinkCommand_Stop);
}


@override
int get hashCode => runtimeType.hashCode;

@override
String toString() {
    return 'FbWifiLinkCommand.stop()';
}


}




// dart format on
