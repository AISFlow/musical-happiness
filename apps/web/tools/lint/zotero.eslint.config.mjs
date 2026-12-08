import js from '@eslint/js';
import globals from 'globals';

export default [
  js.configs.recommended,
  {
    files: ['**/*.js', '**/*.mjs'],
    languageOptions: {
      ecmaVersion: 2024,
      sourceType: 'module',
      globals: {
        ...globals.es2024,
        fetch: 'readonly',
        URL: 'readonly',
        URLSearchParams: 'readonly',
        setTimeout: 'readonly',
        clearTimeout: 'readonly',
      },
    },
    rules: {
      eqeqeq: ['error', 'always'],
      'no-var': 'error',
      'prefer-const': 'error',
      'no-unused-vars': ['error', { argsIgnorePattern: '^_', varsIgnorePattern: '^_' }],
      'no-console': 'error',
      'no-eval': 'error',
      'no-implied-eval': 'error',
    },
  },
  {
    files: ['**/bootstrap.js', '**/prefs.js'],
    languageOptions: {
      sourceType: 'script',
      globals: {
        Cc: 'readonly',
        Ci: 'readonly',
        ChromeUtils: 'readonly',
        Services: 'readonly',
        Zotero: 'readonly',
        fetch: 'readonly',
        pref: 'readonly',
      },
    },
    rules: {
      'no-unused-vars': [
        'error',
        {
          varsIgnorePattern:
            '^(install|startup|shutdown|uninstall|onMainWindowLoad|onMainWindowUnload)$',
          argsIgnorePattern: '^_',
        },
      ],
    },
  },
  {
    files: ['**/preferences.js'],
    languageOptions: {
      sourceType: 'script',
      globals: {
        document: 'readonly',
        window: 'readonly',
        Zotero: 'readonly',
      },
    },
  },
  {
    files: ['**/tests/**/*.mjs'],
    languageOptions: {
      globals: {
        ...globals.node,
      },
    },
  },
];
