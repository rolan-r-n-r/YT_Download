import { MemoryRouter, Route, Routes } from 'react-router-dom';
import { fireEvent, render, screen } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import AppLayout from '../layout/AppLayout';

describe('AppLayout keyboard shortcuts', () => {
  it('navigates routes on Ctrl+1 through Ctrl+5', () => {
    render(
      <MemoryRouter initialEntries={['/']}>
        <Routes>
          <Route path="/" element={<AppLayout />}>
            <Route index element={<div>Route Download</div>} />
            <Route path="queue" element={<div>Route Queue</div>} />
            <Route path="playlist" element={<div>Route Playlist</div>} />
            <Route path="history" element={<div>Route History</div>} />
            <Route path="settings" element={<div>Route Settings</div>} />
          </Route>
        </Routes>
      </MemoryRouter>
    );

    expect(screen.getByText('Route Download')).toBeInTheDocument();

    fireEvent.keyDown(window, { key: '2', ctrlKey: true });
    expect(screen.getByText('Route Queue')).toBeInTheDocument();

    fireEvent.keyDown(window, { key: '3', ctrlKey: true });
    expect(screen.getByText('Route Playlist')).toBeInTheDocument();

    fireEvent.keyDown(window, { key: '4', ctrlKey: true });
    expect(screen.getByText('Route History')).toBeInTheDocument();

    fireEvent.keyDown(window, { key: '5', ctrlKey: true });
    expect(screen.getByText('Route Settings')).toBeInTheDocument();

    fireEvent.keyDown(window, { key: '1', ctrlKey: true });
    expect(screen.getByText('Route Download')).toBeInTheDocument();
  });
});
