import { useState } from 'react';
import { Button } from '../../shared/ui/Button';
import { SettingRow } from '../settings/SettingRow';
import { ChannelCard } from './ChannelCard';
import { fieldProblem, type NotificationControls } from './controls';
import { DraftInput } from './DraftInput';
import { useDraft } from './drafts';
import { CHANNEL_TEXT } from './labels';
import { generateTopic } from './ntfyTopic';
import { SecretField } from './SecretField';

const INFO =
  'Anyone who knows a topic on ntfy.sh can read it. Pick a hard-to-guess name or your own server with a token.';

export const SERVER_CHANGE_WARNING =
  'The access token is removed; enter it again for the new server.';

export function NtfyCard({ controls }: { controls: NotificationControls }) {
  const { settings, ready, save, problemOf, forget } = controls;
  const ntfy = settings.ntfy;
  const [server, setServer] = useDraft(ntfy.server);
  const [topic, setTopic] = useDraft(ntfy.topic);
  // the server the person typed, held until they say whether the token may go
  const [asking, setAsking] = useState<string | null>(null);

  function saveServer(next: string) {
    setAsking(null);
    save('ntfy.server', { ntfy: { server: next } });
  }

  function commitServer() {
    const next = server.trim();
    if (next === ntfy.server || next === asking) return;
    if (ntfy.hasToken) setAsking(next);
    else saveServer(next);
  }

  function commitTopic(text: string) {
    const next = text.trim();
    if (next !== ntfy.topic) save('ntfy.topic', { ntfy: { topic: next } });
  }

  return (
    <ChannelCard
      channel="ntfy"
      controls={controls}
      enabled={ntfy.enabled}
      ready={ntfy.ready}
      events={ntfy.events}
      info={INFO}
    >
      <SettingRow
        label={CHANNEL_TEXT.server}
        error={asking === null ? fieldProblem(problemOf('ntfy.server'), 'ntfy.server') : undefined}
      >
        {(control) => (
          <DraftInput
            control={control}
            value={server}
            disabled={!ready}
            inputMode="url"
            placeholder="https://ntfy.sh"
            onChange={(text) => {
              forget('ntfy.server');
              setAsking(null);
              setServer(text);
            }}
            onCommit={commitServer}
          />
        )}
      </SettingRow>
      {asking !== null && (
        <div role="group" aria-label="Change the server" className="channel-ask">
          <p role="alert">{SERVER_CHANGE_WARNING}</p>
          <div className="actions">
            <Button
              variant="danger"
              onClick={() => {
                saveServer(asking);
              }}
            >
              Change the server
            </Button>
            <Button
              onClick={() => {
                setAsking(null);
                setServer(ntfy.server);
              }}
            >
              Keep the server
            </Button>
          </div>
        </div>
      )}
      <SettingRow
        label={CHANNEL_TEXT.topic}
        error={fieldProblem(problemOf('ntfy.topic'), 'ntfy.topic')}
      >
        {(control) => (
          <>
            <DraftInput
              control={control}
              value={topic}
              disabled={!ready}
              placeholder="nullradix-..."
              onChange={(text) => {
                forget('ntfy.topic');
                setTopic(text);
              }}
              onCommit={() => {
                commitTopic(topic);
              }}
            />
            <Button
              disabled={!ready}
              onClick={() => {
                const next = generateTopic();
                forget('ntfy.topic');
                setTopic(next);
                commitTopic(next);
              }}
            >
              {CHANNEL_TEXT.generate}
            </Button>
          </>
        )}
      </SettingRow>
      <SecretField
        channel="ntfy"
        label={CHANNEL_TEXT.accessToken}
        noun="access token"
        hint="Only needed when your ntfy server asks for one."
        placeholder="tk_..."
        stored={ntfy.hasToken}
        disabled={!ready}
      />
    </ChannelCard>
  );
}
