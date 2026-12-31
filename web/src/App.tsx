import { useAuth0 } from '@auth0/auth0-react'
import {
  Alert,
  AppBar,
  Box,
  Button,
  CircularProgress,
  Container,
  Stack,
  Toolbar,
  Typography,
} from '@mui/material'
import Subscriptions from './Subscriptions'

export default function App() {
  const { isLoading, isAuthenticated, error, user, loginWithRedirect, logout } = useAuth0()

  return (
    <>
      <AppBar position="static">
        <Toolbar>
          <Typography variant="h6" component="h1" sx={{ flexGrow: 1 }}>
            Unopod
          </Typography>
          {isAuthenticated && (
            <Button
              color="inherit"
              onClick={() => logout({ logoutParams: { returnTo: window.location.origin } })}
            >
              Sign out
            </Button>
          )}
        </Toolbar>
      </AppBar>
      <Container maxWidth="md" sx={{ py: 3 }}>
        <Stack spacing={2}>
          {error && <Alert severity="error">{error.message}</Alert>}
          {isLoading ? (
            <Box sx={{ textAlign: 'center' }}>
              <CircularProgress aria-label="Loading" />
            </Box>
          ) : isAuthenticated ? (
            <>
              <Typography color="text.secondary">Signed in as {user?.email ?? user?.name}</Typography>
              <Subscriptions />
            </>
          ) : (
            <Box sx={{ textAlign: 'center', py: 6 }}>
              <Typography sx={{ mb: 2 }}>Sign in to manage your podcasts.</Typography>
              <Button variant="contained" onClick={() => loginWithRedirect()}>
                Sign in
              </Button>
            </Box>
          )}
        </Stack>
      </Container>
    </>
  )
}
