//! A shopping cart: lines, discounts and the total.

use std::collections::HashMap;

const MAX_LINES: usize = 50;

/// One line of the cart.
#[derive(Debug, Clone)]
pub struct Line {
    pub sku: String,
    pub price: f64,
    pub quantity: u32,
}

#[derive(Default)]
pub struct Cart {
    lines: Vec<Line>,
    discounts: HashMap<String, u8>,
}

impl Cart {
    pub fn add(&mut self, line: Line) -> Result<(), String> {
        if self.lines.len() >= MAX_LINES {
            return Err("The cart is full".to_string());
        }
        self.lines.push(line);
        Ok(())
    }

    /// The total, with the best discount taken off.
    pub fn total(&self) -> f64 {
        let base: f64 = self.lines.iter().map(|l| l.price * f64::from(l.quantity)).sum();
        let percent = self.discounts.values().copied().max().unwrap_or(0);
        base * f64::from(100 - percent) / 100.0
    }
}
