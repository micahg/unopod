import { useAuth0 } from '@auth0/auth0-react'
import { cleanup, render, screen, waitFor } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import App from './App'

// Auth0 is replaced, so each test decides who is signed in.
vi.mock('@auth0/auth0-react', () => ({ useAuth0: vi.fn() }))

const loginWithRedirect = vi.fn()
const logout = vi.fn()
const getAccessTokenSilently = vi.fn()

function auth(state: object) {
  vi.mocked(useAuth0).mockReturnValue({
    isLoading: false,
    isAuthenticated: false,
    loginWithRedirect,
    logout,
    getAccessTokenSilently,
    ...state,
  } as unknown as ReturnType<typeof useAuth0>)
}

const signedIn = { isAuthenticated: true, user: { email: 'listener@example.com' } }

const subscription = (n: number) => ({
  feed_url: `https://example.com/${n}.xml`,
  guid: `guid-${n}`,
  is_subscribed: true,
  subscription_changed: '2026-01-01T00:00:00Z',
})

const reply = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status })

/** A pretend backend holding `stored`, answering like the real one. */
function backend(stored: ReturnType<typeof subscription>[] = []) {
  const fake = vi.fn(async (path: string, init?: RequestInit) => {
    const method = init?.method ?? 'GET'
    if (method === 'POST') {
      stored.push(subscription(stored.length + 1))
      return reply({ success: [stored.at(-1)], failure: [] })
    }
    if (method === 'DELETE') {
      stored.splice(
        stored.findIndex((s) => path.endsWith(s.guid)),
        1,
      )
      return reply({ deletion_id: 1 }, 202)
    }
    return reply({ subscriptions: stored })
  })
  vi.stubGlobal('fetch', fake)
  return fake
}

async function addFeed(url: string) {
  await userEvent.type(screen.getByLabelText(/Podcast feed URL/), url)
  await userEvent.click(screen.getByRole('button', { name: 'Add' }))
}

beforeEach(() => {
  loginWithRedirect.mockReset()
  logout.mockReset()
  getAccessTokenSilently.mockReset().mockResolvedValue('a-token')
})
afterEach(cleanup)

describe('signing in', () => {
  it('offers to sign in', async () => {
    auth({})
    render(<App />)
    await userEvent.click(screen.getByRole('button', { name: 'Sign in' }))
    expect(loginWithRedirect).toHaveBeenCalled()
    expect(screen.queryByRole('button', { name: 'Sign out' })).toBeNull()
  })

  it('shows progress while Auth0 loads', () => {
    auth({ isLoading: true })
    render(<App />)
    expect(screen.getByRole('progressbar')).toBeTruthy()
  })

  it('shows why signing in failed', () => {
    auth({ error: new Error('access denied') })
    render(<App />)
    expect(screen.getByText('access denied')).toBeTruthy()
  })

  it('signs out', async () => {
    backend()
    auth(signedIn)
    render(<App />)
    await userEvent.click(screen.getByRole('button', { name: 'Sign out' }))
    expect(logout).toHaveBeenCalled()
  })
})

describe('subscriptions', () => {
  beforeEach(() => auth(signedIn))

  it('lists them, sending the token', async () => {
    const fetch = backend([subscription(1)])
    render(<App />)
    expect(await screen.findByText('https://example.com/1.xml')).toBeTruthy()
    expect(fetch.mock.calls[0][1]?.headers).toEqual({ Authorization: 'Bearer a-token' })
  })

  it('reads every page', async () => {
    vi.stubGlobal('fetch', async (path: string) =>
      path.endsWith('page=1')
        ? reply({ subscriptions: [subscription(1)], next: 'more' })
        : reply({ subscriptions: [subscription(2)] }),
    )
    render(<App />)
    expect(await screen.findByText('https://example.com/2.xml')).toBeTruthy()
    expect(screen.getByText('https://example.com/1.xml')).toBeTruthy()
  })

  it('adds a feed and empties the box', async () => {
    const fetch = backend()
    render(<App />)
    await screen.findByText('No subscriptions yet.')
    await addFeed('https://example.com/1.xml')

    expect(await screen.findByText('https://example.com/1.xml')).toBeTruthy()
    expect(screen.getByLabelText<HTMLInputElement>(/Podcast feed URL/).value).toBe('')
    const posted = fetch.mock.calls.find(([, init]) => init?.method === 'POST')
    expect(JSON.parse(String(posted?.[1]?.body))).toEqual({
      subscriptions: [{ feed_url: 'https://example.com/1.xml' }],
    })
  })

  it('shows why a feed was refused, and keeps what was typed', async () => {
    vi.stubGlobal('fetch', async (_path: string, init?: RequestInit) =>
      init?.method === 'POST'
        ? reply({ success: [], failure: [{ message: 'only http and https' }] })
        : reply({ subscriptions: [] }),
    )
    render(<App />)
    await addFeed('ftp://example.com/feed')

    expect(await screen.findByText('only http and https')).toBeTruthy()
    expect(screen.getByLabelText<HTMLInputElement>(/Podcast feed URL/).value).toBe(
      'ftp://example.com/feed',
    )
  })

  it("shows the server's error message", async () => {
    vi.stubGlobal('fetch', async () => reply({ code: 500, message: 'internal error' }, 500))
    render(<App />)
    expect(await screen.findByText('500: internal error')).toBeTruthy()
  })

  it('copes with an error that is not JSON', async () => {
    vi.stubGlobal('fetch', async () => new Response('<html>', { status: 502, statusText: 'Bad Gateway' }))
    render(<App />)
    expect(await screen.findByText('502: Bad Gateway')).toBeTruthy()
  })

  it('says so when there is no token', async () => {
    getAccessTokenSilently.mockResolvedValue(undefined)
    backend()
    render(<App />)
    expect(await screen.findByText(/Could not get a token/)).toBeTruthy()
  })

  it('signs in again when the saved sign-in has expired', async () => {
    getAccessTokenSilently.mockRejectedValue(
      Object.assign(new Error('Unknown or invalid refresh token.'), { error: 'invalid_grant' }),
    )
    backend()
    render(<App />)
    await waitFor(() => expect(loginWithRedirect).toHaveBeenCalled())
  })

  it('does not redirect on other token errors', async () => {
    getAccessTokenSilently.mockRejectedValue(new Error('offline'))
    backend()
    render(<App />)
    expect(await screen.findByText('offline')).toBeTruthy()
    expect(loginWithRedirect).not.toHaveBeenCalled()
  })

  it('removes a feed once confirmed', async () => {
    const fetch = backend([subscription(1)])
    vi.spyOn(window, 'confirm').mockReturnValue(true)
    render(<App />)
    await userEvent.click(await screen.findByRole('button', { name: 'Remove' }))

    await waitFor(() => expect(screen.queryByText('https://example.com/1.xml')).toBeNull())
    expect(fetch).toHaveBeenCalledWith(
      '/v1/subscriptions/guid-1',
      expect.objectContaining({ method: 'DELETE' }),
    )
  })

  it('keeps the feed when removal is cancelled', async () => {
    const fetch = backend([subscription(1)])
    vi.spyOn(window, 'confirm').mockReturnValue(false)
    render(<App />)
    await userEvent.click(await screen.findByRole('button', { name: 'Remove' }))

    expect(screen.getByText('https://example.com/1.xml')).toBeTruthy()
    expect(fetch).toHaveBeenCalledTimes(1)
  })
})
