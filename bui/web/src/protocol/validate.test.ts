import { describe, expect, it } from 'vitest';
import { checkChoice, checkStepper, checkText, codePointLength, compilePattern } from './validate';

describe('client-side validation mirrors bui::validate', () => {
  it('counts Unicode code points', () => {
    expect(codePointLength('ñandú')).toBe(5);
    expect(codePointLength('😀😀')).toBe(2);
    expect(checkText({ max_len: 2 }, 'T', '😀😀')).toBeNull();
    expect(checkText({ max_len: 1 }, 'T', '😀😀')).toBe('T must be 1 characters or fewer.');
  });

  it('checks required, lengths and pattern in the server order with its messages', () => {
    const rules = { required: true, min_len: 2, max_len: 5, pattern: '^[a-zñ]+$' };
    expect(checkText(rules, 'Title', '')).toBe('Title is required.');
    expect(checkText(rules, 'What is it?', '')).toBe('Please answer this one.');
    expect(checkText(rules, 'Title', 'a')).toBe('Title must be at least 2 characters.');
    expect(checkText(rules, 'Title', 'abcdef')).toBe('Title must be 5 characters or fewer.');
    expect(checkText(rules, 'Title', 'AB')).toBe('Title is not in the expected format.');
    expect(checkText({ ...rules, pattern_message: 'Lower case only.' }, 'Title', 'AB')).toBe(
      'Lower case only.',
    );
    expect(checkText(rules, 'Title', 'ñu')).toBeNull();
  });

  it('only checks empty optional values with required', () => {
    expect(checkText({ min_len: 4, pattern: '^x$' }, 'Code', '')).toBeNull();
  });

  it('refuses unanchored or invalid patterns (left to the server)', () => {
    expect(compilePattern('[a-z]+')).toBeNull();
    expect(compilePattern('^(?<=a)b$')).not.toBeNull(); // compiles in JS; the server rejects such documents
    expect(compilePattern('^[$')).toBeNull();
    expect(checkText({ pattern: '[a-z]+' }, 'T', 'ABC')).toBeNull();
  });

  it('checks choices and steppers', () => {
    const options = [{ value: '7' }, { value: '30' }];
    expect(checkChoice(true, 'Duration', options, null)).toBe('Duration is required.');
    expect(checkChoice(false, 'Duration', options, null)).toBeNull();
    expect(checkChoice(true, 'Duration', options, '9')).toBe(
      'Choose one of the options for Duration.',
    );
    expect(checkStepper('Count', 0, 10, 2, 11)).toBe('Count must be between 0 and 10.');
    expect(checkStepper('Count', 0, 10, 2, 3)).toBe('Count must be in steps of 2.');
    expect(checkStepper('Count', 1, 10, 2, 3)).toBeNull();
  });
});
