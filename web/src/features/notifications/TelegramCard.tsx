import { useRef, useState } from 'react';
import { ApiProblemError } from '../../shared/api/errors';
import { problemMessage } from '../../shared/api/problemMessage';
import { Button } from '../../shared/ui/Button';
import { FormError } from '../../shared/ui/FormError';
import { SettingRow } from '../settings/SettingRow';
import { ChannelCard } from './ChannelCard';
import { fieldProblem, type NotificationControls } from './controls';
import { DraftInput } from './DraftInput';
import { useDraft } from './drafts';
import { CHANNEL_TEXT } from './labels';
import { useTelegramChats, type TelegramChat } from './queries';
import { SecretField } from './SecretField';

export const FIND_CHAT_HINT = 'Send any message to your bot first, then choose Find chat.';

export const FIND_CHAT_NEEDS_TOKEN = 'Find chat needs the bot token, so save it first.';

export const FIND_CHAT_HELP =
  'Telegram keeps updates for 24 h, so a chat must have written to the bot recently to be listed; otherwise enter the chat id by hand.';

// The bot's refusal carries Telegram's own answer; other client errors show the daemon's text.
function chatsProblem(error: unknown): string | null {
  if (error instanceof ApiProblemError && error.code === 'notification-failed') {
    return error.detail;
  }
  return problemMessage(error, {}, 'Could not look for chats.');
}

function ChatPicker({
  chats,
  onPick,
  onClose,
}: {
  chats: ReturnType<typeof useTelegramChats>;
  onPick: (chat: TelegramChat) => void;
  onClose: () => void;
}) {
  return (
    <div role="group" aria-label="Chats the bot saw" className="chat-picker">
      {chats.isPending && <p role="status">Looking for chats...</p>}
      {chats.isError && <FormError message={chatsProblem(chats.error)} />}
      {chats.isSuccess && chats.data.length === 0 && (
        <p role="status">No chat found. Send a message to your bot, then choose Find chat again.</p>
      )}
      {chats.isSuccess && chats.data.length > 0 && (
        <ul className="chat-list">
          {chats.data.map((chat) => (
            <li key={chat.id}>
              <button
                type="button"
                className="btn chat-pick"
                onClick={() => {
                  onPick(chat);
                }}
              >
                <span>{chat.title === '' ? 'Chat without a name' : chat.title}</span>
                <span className="muted mono">{chat.id}</span>
              </button>
            </li>
          ))}
        </ul>
      )}
      <p className="setting-hint">{FIND_CHAT_HELP}</p>
      <Button onClick={onClose}>Close</Button>
    </div>
  );
}

export function TelegramCard({ controls }: { controls: NotificationControls }) {
  const { settings, ready, save, problemOf, forget } = controls;
  const telegram = settings.telegram;
  const [chatId, setChatId] = useDraft(telegram.chatId);
  const chats = useTelegramChats();
  const [searching, setSearching] = useState(false);
  const finder = useRef<HTMLDivElement>(null);

  function commit(text: string) {
    const next = text.trim();
    if (next !== telegram.chatId) save('telegram.chatId', { telegram: { chatId: next } });
  }

  function close() {
    setSearching(false);
    chats.reset();
    // the list is gone, so the focus goes back to the button that opened it
    finder.current?.querySelector('button')?.focus();
  }

  return (
    <ChannelCard
      channel="telegram"
      controls={controls}
      enabled={telegram.enabled}
      ready={telegram.ready}
      events={telegram.events}
    >
      <SecretField
        channel="telegram"
        label={CHANNEL_TEXT.botToken}
        noun="bot token"
        hint="Create a bot with BotFather in Telegram and paste its token."
        placeholder="123456:ABC-..."
        stored={telegram.hasToken}
        disabled={!ready}
      />
      <SettingRow
        label={CHANNEL_TEXT.chatId}
        hint={telegram.hasToken ? FIND_CHAT_HINT : `${FIND_CHAT_HINT} ${FIND_CHAT_NEEDS_TOKEN}`}
        error={fieldProblem(problemOf('telegram.chatId'), 'telegram.chatId')}
      >
        {(control) => (
          <div className="contents" ref={finder}>
            <DraftInput
              control={control}
              value={chatId}
              disabled={!ready}
              placeholder="-1001234567890"
              onChange={(text) => {
                forget('telegram.chatId');
                setChatId(text);
              }}
              onCommit={() => {
                commit(chatId);
              }}
            />
            <Button
              {...(control['aria-describedby'] && {
                'aria-describedby': control['aria-describedby'],
              })}
              disabled={!ready || !telegram.hasToken || chats.isPending}
              onClick={() => {
                setSearching(true);
                chats.mutate();
              }}
            >
              {CHANNEL_TEXT.findChat}
            </Button>
          </div>
        )}
      </SettingRow>
      {searching && (
        <ChatPicker
          chats={chats}
          onPick={(chat) => {
            forget('telegram.chatId');
            setChatId(chat.id);
            save('telegram.chatId', { telegram: { chatId: chat.id } });
            close();
          }}
          onClose={close}
        />
      )}
    </ChannelCard>
  );
}
