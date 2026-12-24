create table fruit(id integer primary key, name text, price real);
insert into fruit(name,price) values('มะม่วงน้ำดอกไม้',45.5),('Durian, large',180),('日本',7);
select * from fruit;
select count(*) as n, sum(price) as total from fruit;
