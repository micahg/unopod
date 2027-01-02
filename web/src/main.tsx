import { Auth0Provider } from '@auth0/auth0-react'
import { CssBaseline, ThemeProvider, createTheme } from '@mui/material'
import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import App from './App'

// Follows the system's light or dark setting.
const theme = createTheme({ colorSchemes: { light: true, dark: true } })

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <ThemeProvider theme={theme}>
      <CssBaseline />
      <Auth0Provider
        domain={import.meta.env.VITE_AUTH0_DOMAIN}
        clientId={import.meta.env.VITE_AUTH0_CLIENT_ID}
        // Stay signed in across reloads: keep the tokens in the browser and
        // renew them with a refresh token, which needs no third-party cookies.
        useRefreshTokens
        cacheLocation="localstorage"
        authorizationParams={{
          audience: import.meta.env.VITE_AUTH0_AUDIENCE,
          redirect_uri: window.location.origin,
        }}
      >
        <App />
      </Auth0Provider>
    </ThemeProvider>
  </StrictMode>,
)
