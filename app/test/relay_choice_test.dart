import 'package:ferrybeam/backend/models.dart';
import 'package:ferrybeam/backend/relay_choice.dart';
import 'package:flutter_test/flutter_test.dart';

const _official = 'https://relay.ferrybeam.app';
const _server = 'https://api.ferrybeam.app';

const _settings = NodeSettings(
  relayPolicy: RelayPolicy.standard,
  autoDownloadLimit: null,
  downloadDir: '/d',
  serverUrl: 'https://old.server',
);

void main() {
  test('the choice is read back from the saved address', () {
    expect(relayChoiceOf(null, official: _official), RelayChoice.irohPublic);
    expect(relayChoiceOf('  ', official: _official), RelayChoice.irohPublic);
    expect(relayChoiceOf(_official, official: _official), RelayChoice.official);
    expect(
      relayChoiceOf('HTTPS://Relay.FerryBeam.app./', official: _official),
      RelayChoice.official,
    );
    expect(
      relayChoiceOf('https://my.relay', official: _official),
      RelayChoice.custom,
    );
    // Without an official relay in the build nothing maps to it.
    expect(relayChoiceOf(_official, official: ''), RelayChoice.custom);
  });

  test('applying a choice', () {
    final iroh = withRelayChoice(
      _settings.copyWith(relayUrl: 'https://x.y'),
      RelayChoice.irohPublic,
    );
    expect(iroh.relayUrl, isNull);
    expect(iroh.serverUrl, 'https://old.server');

    final official = withRelayChoice(
      _settings,
      RelayChoice.official,
      official: _official,
      officialServer: _server,
    );
    expect(official.relayUrl, _official);
    expect(official.serverUrl, _server);

    final officialNoServer = withRelayChoice(
      _settings,
      RelayChoice.official,
      official: _official,
      officialServer: '',
    );
    expect(officialNoServer.serverUrl, 'https://old.server');

    final custom = withRelayChoice(
      _settings,
      RelayChoice.custom,
      custom: ' https://my.relay ',
    );
    expect(custom.relayUrl, 'https://my.relay');
    expect(custom.serverUrl, 'https://old.server');
  });

  test('address validation', () {
    expect(validateRelayUrl(''), RelayUrlProblem.empty);
    expect(
      validateRelayUrl('http://relay.example.com'),
      RelayUrlProblem.notHttps,
    );
    expect(validateRelayUrl('relay.example.com'), RelayUrlProblem.notHttps);
    expect(validateRelayUrl('https://'), RelayUrlProblem.invalid);
    expect(validateRelayUrl('https://localhost'), RelayUrlProblem.invalid);
    expect(validateRelayUrl('https://a b.com'), RelayUrlProblem.invalid);
    expect(
      validateRelayUrl('https://relay.example.com/?x=1'),
      RelayUrlProblem.hasQuery,
    );
    expect(validateRelayUrl('https://relay.example.com'), isNull);
    expect(validateRelayUrl(' https://relay.example.com:8443/ '), isNull);
  });
}
