import { useAuth0 } from '@auth0/auth0-react'
import {
  Alert,
  Button,
  List,
  ListItem,
  ListItemText,
  Paper,
  Stack,
  TextField,
  Typography,
} from '@mui/material'
import { type FormEvent, useCallback, useEffect, useState } from 'react'
import { type Subscription, addSubscription, deleteSubscription, listSubscriptions } from './api'

const EXPIRED = ['login_required', 'missing_refresh_token', 'invalid_grant']

export default function Subscriptions() {
  const { getAccessTokenSilently, loginWithRedirect } = useAuth0()
  const [list, setList] = useState<Subscription[]>()
  const [url, setUrl] = useState('')
  const [busy, setBusy] = useState(false)
  const [problem, setProblem] = useState('')

  const token = useCallback(async () => {
    let value
    try {
      value = await getAccessTokenSilently()
    } catch (error) {
      // The saved sign-in can no longer be renewed, so start a new one.
      const code = (error as { error?: string }).error
      if (code && EXPIRED.includes(code)) await loginWithRedirect()
      throw error
    }
    if (!value) throw new Error('Could not get a token. Sign out and in again.')
    return value
  }, [getAccessTokenSilently, loginWithRedirect])

  const load = useCallback(async () => {
    setList(await listSubscriptions(await token()))
  }, [token])

  const report = (error: unknown) =>
    setProblem(error instanceof Error ? error.message : String(error))

  useEffect(() => {
    load().catch(report)
  }, [load])

  async function add(event: FormEvent) {
    event.preventDefault()
    setBusy(true)
    setProblem('')
    try {
      await addSubscription(await token(), url.trim())
      setUrl('')
      await load()
    } catch (error) {
      report(error)
    } finally {
      setBusy(false)
    }
  }

  async function remove(subscription: Subscription) {
    if (!window.confirm(`Remove ${subscription.feed_url}?`)) return
    setBusy(true)
    setProblem('')
    try {
      await deleteSubscription(await token(), subscription.guid)
      await load()
    } catch (error) {
      report(error)
    } finally {
      setBusy(false)
    }
  }

  return (
    <>
      <Stack component="form" direction="row" spacing={1} onSubmit={add}>
        <TextField
          label="Podcast feed URL"
          type="url"
          size="small"
          fullWidth
          required
          value={url}
          onChange={(event) => setUrl(event.target.value)}
        />
        <Button type="submit" variant="contained" disabled={busy}>
          Add
        </Button>
      </Stack>
      {problem && <Alert severity="error">{problem}</Alert>}
      {list?.length === 0 && <Typography>No subscriptions yet.</Typography>}
      {list && list.length > 0 && (
        <Paper variant="outlined">
          <List>
            {list.map((subscription) => (
              <ListItem
                key={subscription.guid}
                secondaryAction={
                  <Button color="error" disabled={busy} onClick={() => remove(subscription)}>
                    Remove
                  </Button>
                }
                sx={{ pr: 14 }}
              >
                <ListItemText
                  primary={subscription.feed_url}
                  secondary={`Changed ${new Date(subscription.subscription_changed).toLocaleString()}`}
                  sx={{ overflowWrap: 'anywhere' }}
                />
              </ListItem>
            ))}
          </List>
        </Paper>
      )}
    </>
  )
}
