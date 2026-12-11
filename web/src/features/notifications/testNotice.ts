import { ApiProblemError } from '../../shared/api/errors';

export interface TestFailure {
  title: string;
  // what the daemon said, when it said anything we can show
  detail: string | null;
}

// Says why a test notice did not go: the channel is not ready, it refused, or something else.
export function testFailure(
  error: unknown,
  noun: 'delivery' | 'channel' = 'delivery',
): TestFailure {
  if (error instanceof ApiProblemError) {
    if (error.code === 'notification-channel-not-ready') {
      return { title: `This ${noun} is not ready`, detail: error.detail };
    }
    if (error.code === 'notification-failed') {
      return { title: 'The notice did not arrive', detail: error.detail };
    }
    if (error.status < 500 && error.status !== 401) {
      return { title: 'Could not send the test notice', detail: error.detail };
    }
  }
  return { title: 'Could not send the test notice', detail: null };
}
