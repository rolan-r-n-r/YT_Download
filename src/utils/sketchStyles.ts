import type { SxProps, Theme } from '@mui/material';

/** Asymmetric hand-drawn sketch border radius used across cards, badges, and buttons. */
export const SKETCH_RADIUS = '255px 15px 225px 15px/15px 225px 15px 255px';

/** Primary ink-blue accent matching `--color-blue` in `src/index.css`. */
export const SKETCH_BLUE = '#2d5da1';

/** Shared outline styling for sketch-themed TextField inputs. */
export const SKETCH_INPUT_SX: SxProps<Theme> = {
  '& .MuiOutlinedInput-root': {
    bgcolor: 'transparent',
    fontFamily: 'Patrick Hand',
    fontSize: '1rem',
    '& fieldset': {
      borderColor: 'text.primary',
      borderWidth: 2,
      borderStyle: 'solid',
      borderRadius: SKETCH_RADIUS,
    },
    '&:hover fieldset': { borderColor: 'primary.main' },
    '&.Mui-focused fieldset': { borderColor: 'primary.main', borderWidth: 3 },
  },
};
