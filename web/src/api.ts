export interface Subscription {
  feed_url: string
  guid: string
  /** Set when the podcast has since been given another GUID. */
  new_guid?: string
  is_subscribed: boolean
  subscription_changed: string
}

interface Page {
  subscriptions: Subscription[]
  next?: string
}

interface AddResponse {
  success: Subscription[]
  failure: { feed_url: string; message: string }[]
}

async function call<T>(token: string, path: string, init?: RequestInit): Promise<T> {
  const response = await fetch(path, {
    ...init,
    headers: { Authorization: `Bearer ${token}` },
  })
  if (!response.ok) {
    const problem = await response.json().catch(() => undefined)
    throw new Error(`${response.status}: ${problem?.message ?? response.statusText}`)
  }
  return response.json()
}

export async function listSubscriptions(token: string): Promise<Subscription[]> {
  const all: Subscription[] = []
  for (let page = 1; ; page++) {
    const result = await call<Page>(token, `/v1/subscriptions?per_page=100&page=${page}`)
    all.push(...result.subscriptions)
    if (!result.next) return all
  }
}

export async function addSubscription(token: string, feedUrl: string): Promise<void> {
  const result = await call<AddResponse>(token, '/v1/subscriptions', {
    method: 'POST',
    body: JSON.stringify({ subscriptions: [{ feed_url: feedUrl }] }),
  })
  // A bad URL still gets a 200, with the reason in `failure`.
  if (result.failure.length > 0) {
    throw new Error(result.failure[0].message)
  }
}

export async function deleteSubscription(token: string, guid: string): Promise<void> {
  await call(token, `/v1/subscriptions/${guid}`, { method: 'DELETE' })
}
