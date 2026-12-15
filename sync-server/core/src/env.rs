pub trait Clock {
    fn now_ms(&self) -> i64;
}

pub trait Entropy {
    fn fill(&mut self, buf: &mut [u8]);
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixed(i64);
    impl Clock for Fixed {
        fn now_ms(&self) -> i64 {
            self.0
        }
    }

    struct Counting(u8);
    impl Entropy for Counting {
        fn fill(&mut self, buf: &mut [u8]) {
            for b in buf {
                *b = self.0;
                self.0 = self.0.wrapping_add(1);
            }
        }
    }

    #[test]
    fn the_traits_are_object_safe_and_injectable() {
        let c: &dyn Clock = &Fixed(42);
        assert_eq!(c.now_ms(), 42);
        let mut e = Counting(7);
        let r: &mut dyn Entropy = &mut e;
        let mut buf = [0u8; 3];
        r.fill(&mut buf);
        assert_eq!(buf, [7, 8, 9]);
    }
}
